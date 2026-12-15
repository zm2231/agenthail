package registry

import (
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"time"
)

// The event carries the client key: only paired hosts may read it.
const ClaudePoolEvent = "claude.pool"

type ClaudePool struct {
	Proxy      string    `json:"proxy"`
	URL        string    `json:"url"`
	ClientKey  string    `json:"clientKey"`
	On         bool      `json:"on"`
	ChangedAt  time.Time `json:"changedAt"`
	OriginHost string    `json:"originHost"`
}

func (p ClaudePool) valid() error {
	if p.Proxy == "" || p.URL == "" || p.ClientKey == "" || p.OriginHost == "" || strings.ContainsAny(p.ClientKey, "\r\n") {
		return errors.New("a Claude pool names its proxy, address, client key and origin host")
	}
	return nil
}

func (p ClaudePool) newerThan(other ClaudePool) bool {
	if !p.ChangedAt.Equal(other.ChangedAt) {
		return p.ChangedAt.After(other.ChangedAt)
	}
	return p.OriginHost > other.OriginHost
}

const claudePoolColumns = `proxy,url,client_key,enabled,changed_at_ms,origin_host`

func scanClaudePool(row rowScanner) (ClaudePool, error) {
	var pool ClaudePool
	var at int64
	err := row.Scan(&pool.Proxy, &pool.URL, &pool.ClientKey, &pool.On, &at, &pool.OriginHost)
	pool.ChangedAt = time.UnixMilli(at)
	return pool, err
}

func claudePoolFrom(row rowScanner) (*ClaudePool, error) {
	pool, err := scanClaudePool(row)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	return &pool, nil
}

func (r *Registry) ClaudePool() (*ClaudePool, error) {
	return claudePoolFrom(r.read.QueryRow(`SELECT ` + claudePoolColumns + ` FROM claude_pool WHERE id=1`))
}

func (r *Registry) SetClaudePool(pool ClaudePool) (ClaudePool, error) {
	identity, err := r.HostIdentity()
	if err != nil {
		return ClaudePool{}, fmt.Errorf("read this host's identity: %w", err)
	}
	pool.OriginHost, pool.ChangedAt = identity.ID, r.now().Truncate(time.Millisecond)
	if err := pool.valid(); err != nil {
		return ClaudePool{}, err
	}
	tx, err := r.db.Begin()
	if err != nil {
		return ClaudePool{}, err
	}
	defer tx.Rollback()
	current, err := claudePoolFrom(tx.QueryRow(`SELECT ` + claudePoolColumns + ` FROM claude_pool WHERE id=1`))
	if err != nil {
		return ClaudePool{}, err
	}
	if current != nil && !pool.ChangedAt.After(current.ChangedAt) {
		pool.ChangedAt = current.ChangedAt.Add(time.Millisecond)
	}
	if err := putClaudePoolTx(tx, pool); err != nil {
		return ClaudePool{}, err
	}
	return pool, tx.Commit()
}

func (r *Registry) AdoptClaudePool(pool ClaudePool) (bool, error) {
	if pool.valid() != nil {
		return false, nil
	}
	tx, err := r.db.Begin()
	if err != nil {
		return false, err
	}
	defer tx.Rollback()
	current, err := claudePoolFrom(tx.QueryRow(`SELECT ` + claudePoolColumns + ` FROM claude_pool WHERE id=1`))
	if err != nil {
		return false, err
	}
	if current != nil && !pool.newerThan(*current) {
		return false, nil
	}
	pool.ChangedAt = pool.ChangedAt.Truncate(time.Millisecond)
	if err := putClaudePoolTx(tx, pool); err != nil {
		return false, err
	}
	return true, tx.Commit()
}

func putClaudePoolTx(tx *sql.Tx, pool ClaudePool) error {
	if _, err := tx.Exec(`INSERT INTO claude_pool(id,`+claudePoolColumns+`) VALUES(1,?,?,?,?,?,?)
		ON CONFLICT(id) DO UPDATE SET proxy=excluded.proxy, url=excluded.url, client_key=excluded.client_key, enabled=excluded.enabled, changed_at_ms=excluded.changed_at_ms, origin_host=excluded.origin_host`,
		pool.Proxy, pool.URL, pool.ClientKey, pool.On, pool.ChangedAt.UnixMilli(), pool.OriginHost); err != nil {
		return err
	}
	payload, err := json.Marshal(pool)
	if err != nil {
		return err
	}
	_, _, err = appendCatalogEventTx(tx, CatalogEvent{DedupeKey: fmt.Sprintf("%s:%d:%s", ClaudePoolEvent, pool.ChangedAt.UnixMilli(), pool.OriginHost), Type: ClaudePoolEvent, EntityID: pool.Proxy, Payload: payload})
	return err
}

type SessionLaunch struct {
	Proxy string    `json:"proxy,omitempty"`
	Why   string    `json:"why,omitempty"`
	At    time.Time `json:"at"`
}

func (l SessionLaunch) Pooled() bool { return l.Proxy != "" }

// Written before the process opens, when a new session has no sessions row
// yet, so the table holds no foreign key and a trigger drops it instead.
func (r *Registry) RecordSessionLaunch(sessionID string, launch SessionLaunch) error {
	if sessionID == "" || (launch.Proxy == "") == (launch.Why == "") {
		return errors.New("a session launch names its session and either the pool's proxy or why not")
	}
	_, err := r.db.Exec(`INSERT INTO session_launches(session_id,proxy,why,at_ms) VALUES(?,?,?,?)
		ON CONFLICT(session_id) DO UPDATE SET proxy=excluded.proxy, why=excluded.why, at_ms=excluded.at_ms`,
		sessionID, launch.Proxy, launch.Why, launch.At.UnixMilli())
	return err
}

func (r *Registry) SessionLaunch(sessionID string) (SessionLaunch, bool, error) {
	var launch SessionLaunch
	var at int64
	err := r.read.QueryRow(`SELECT proxy,why,at_ms FROM session_launches WHERE session_id=?`, sessionID).Scan(&launch.Proxy, &launch.Why, &at)
	if errors.Is(err, sql.ErrNoRows) {
		return SessionLaunch{}, false, nil
	}
	launch.At = time.UnixMilli(at)
	return launch, err == nil, err
}

func (r *Registry) PooledSessions(proxy string) ([]string, error) {
	rows, err := r.read.Query(`SELECT session_id FROM session_launches WHERE proxy=? ORDER BY session_id`, proxy)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	ids := []string{}
	for rows.Next() {
		var id string
		if err := rows.Scan(&id); err != nil {
			return nil, err
		}
		ids = append(ids, id)
	}
	return ids, rows.Err()
}
