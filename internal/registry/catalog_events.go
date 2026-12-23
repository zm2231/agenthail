package registry

import (
	"crypto/rand"
	"database/sql"
	"encoding/hex"
	"fmt"
	"strings"
	"time"
)

const (
	catalogEventRetention = 4096
	catalogEventAge       = 72 * time.Hour
	catalogEventExpiry    = 64
)

type CatalogEvent struct {
	Seq       uint64
	DedupeKey string
	Type      string
	EntityID  string
	Payload   []byte
	CreatedAt time.Time
}

type CatalogEventWindow struct {
	Events      []CatalogEvent
	HostEpoch   string
	EarliestSeq uint64
	LatestSeq   uint64
	Gap         bool
	Collapsed   bool
}

// recordObservedSubagents gives each stored projection the observed subagent
// count the hidden count is added to. A projection written before hidden
// counts existed holds only the subagents its surface observed.
func recordObservedSubagents(tx *sql.Tx) error {
	_, err := tx.Exec(`UPDATE catalog_sessions SET projection_fingerprint=json_set(projection_fingerprint,'$.observedSubagents',json_extract(projection_fingerprint,'$.subagents'))
		WHERE json_valid(projection_fingerprint) AND json_type(projection_fingerprint,'$.subagents')='object' AND json_type(projection_fingerprint,'$.observedSubagents') IS NULL AND json_type(projection_fingerprint,'$.hiddenSubagents') IS NULL`)
	return err
}

func (r *Registry) CatalogState() (string, uint64, error) {
	tx, err := r.read.Begin()
	if err != nil {
		return "", 0, err
	}
	defer tx.Rollback()
	epoch, err := catalogHostEpochTx(tx, false)
	if err != nil {
		return "", 0, err
	}
	var latest sql.NullInt64
	if err := tx.QueryRow(`SELECT MAX(seq) FROM catalog_events`).Scan(&latest); err != nil {
		return "", 0, err
	}
	if err := tx.Commit(); err != nil {
		return "", 0, err
	}
	if !latest.Valid {
		return epoch, 0, nil
	}
	if latest.Int64 < 0 {
		return "", 0, fmt.Errorf("invalid catalog sequence")
	}
	return epoch, uint64(latest.Int64), nil
}

func (r *Registry) AppendCatalogEvent(input CatalogEvent) (CatalogEvent, bool, error) {
	tx, err := r.db.Begin()
	if err != nil {
		return CatalogEvent{}, false, err
	}
	defer tx.Rollback()
	event, created, err := r.AppendCatalogEventTx(tx, input)
	if err != nil {
		return CatalogEvent{}, false, err
	}
	if err := tx.Commit(); err != nil {
		return CatalogEvent{}, false, err
	}
	return event, created, nil
}

func (r *Registry) AppendCatalogEventTx(tx *sql.Tx, input CatalogEvent) (CatalogEvent, bool, error) {
	return appendCatalogEventTx(tx, input)
}

func appendCatalogEventTx(tx *sql.Tx, input CatalogEvent) (CatalogEvent, bool, error) {
	event, created, err := insertCatalogEventTx(tx, input)
	if err != nil || !created {
		return event, created, err
	}
	if err := trimCatalogEventsAfterTx(tx, event.Seq); err != nil {
		return CatalogEvent{}, false, err
	}
	return event, true, nil
}

func trimCatalogEventsAfterTx(tx *sql.Tx, latest uint64) error {
	return trimCatalogEventsTx(tx, int64(latest)-catalogEventRetention, time.Now().Add(-catalogEventAge))
}

func insertCatalogEventTx(tx *sql.Tx, input CatalogEvent) (CatalogEvent, bool, error) {
	if tx == nil {
		return CatalogEvent{}, false, fmt.Errorf("catalog event transaction is required")
	}
	if strings.TrimSpace(input.DedupeKey) == "" || strings.TrimSpace(input.Type) == "" {
		return CatalogEvent{}, false, fmt.Errorf("catalog event requires dedupe key and type")
	}
	if input.CreatedAt.IsZero() {
		input.CreatedAt = time.Now().UTC()
	} else {
		input.CreatedAt = input.CreatedAt.UTC()
	}
	input.Payload = append([]byte(nil), input.Payload...)
	if _, err := catalogHostEpochTx(tx, true); err != nil {
		return CatalogEvent{}, false, err
	}
	if existing, err := catalogEventByDedupeKey(tx, input.DedupeKey); err == nil {
		return existing, false, nil
	} else if err != sql.ErrNoRows {
		return CatalogEvent{}, false, err
	}
	result, err := tx.Exec(`INSERT INTO catalog_events(dedupe_key,type,entity_id,payload,created_at) VALUES(?,?,?,?,?)`, input.DedupeKey, input.Type, input.EntityID, input.Payload, formatTimestamp(input.CreatedAt))
	if err != nil {
		return CatalogEvent{}, false, err
	}
	sequence, err := result.LastInsertId()
	if err != nil {
		return CatalogEvent{}, false, err
	}
	input.Seq = uint64(sequence)
	return input, true, nil
}

func trimCatalogEventsTx(tx *sql.Tx, through int64, expired time.Time) error {
	if through < 1 {
		return nil
	}
	var collapsed int64
	if err := tx.QueryRow(`SELECT events_collapsed_seq FROM catalog_state WHERE id=1`).Scan(&collapsed); err != nil {
		return err
	}
	if collapsed < through {
		if _, err := tx.Exec(`DELETE FROM catalog_events WHERE seq IN (
			SELECT old.seq FROM (SELECT DISTINCT entity_id FROM catalog_events WHERE seq>? AND seq<=? AND type='session.upserted') moved
			JOIN catalog_events old ON old.type='session.upserted' AND old.entity_id=moved.entity_id AND old.seq<=?
			WHERE EXISTS (SELECT 1 FROM catalog_events later WHERE later.type='session.upserted' AND later.entity_id=old.entity_id AND later.seq>old.seq))`, collapsed, through, through); err != nil {
			return err
		}
		if _, err := tx.Exec(`UPDATE catalog_state SET events_collapsed_seq=? WHERE id=1`, through); err != nil {
			return err
		}
	}
	cutoff := formatTimestamp(expired)
	var oldest int64
	var createdAt string
	if err := tx.QueryRow(`SELECT seq,created_at FROM catalog_events ORDER BY seq LIMIT 1`).Scan(&oldest, &createdAt); err != nil {
		return err
	}
	if oldest > through || createdAt >= cutoff {
		return nil
	}
	var last int64
	if err := tx.QueryRow(`SELECT MAX(seq) FROM (SELECT seq,created_at FROM catalog_events WHERE seq<=? ORDER BY seq LIMIT ?) WHERE created_at<?`, through, catalogEventExpiry, cutoff).Scan(&last); err != nil {
		return err
	}
	if _, err := tx.Exec(`DELETE FROM catalog_events WHERE seq<=?`, last); err != nil {
		return err
	}
	_, err := tx.Exec(`UPDATE catalog_state SET events_expired_seq=? WHERE id=1`, last)
	return err
}

func (r *Registry) BeginSessionJournalSource(sessionID string) (string, error) {
	if strings.TrimSpace(sessionID) == "" {
		return "", fmt.Errorf("session id is required")
	}
	epoch, err := catalogRandomID()
	if err != nil {
		return "", err
	}
	result, err := r.db.Exec(`UPDATE session_journal_state SET source_epoch=? WHERE session_id=?`, epoch, sessionID)
	if err != nil {
		return "", err
	}
	n, err := result.RowsAffected()
	if err != nil {
		return "", err
	}
	if n == 0 {
		if _, err := r.db.Exec(`INSERT INTO session_journal_state(session_id,next_seq,retained_bytes,source_epoch) VALUES(?,0,0,?)`, sessionID, epoch); err != nil {
			return "", err
		}
	}
	return epoch, nil
}

func catalogHostEpochTx(tx *sql.Tx, create bool) (string, error) {
	var epoch string
	err := tx.QueryRow(`SELECT host_epoch FROM catalog_state WHERE id=1`).Scan(&epoch)
	if err == nil {
		return epoch, nil
	}
	if err != sql.ErrNoRows || !create {
		return "", err
	}
	epoch, err = catalogRandomID()
	if err != nil {
		return "", err
	}
	if _, err := tx.Exec(`INSERT INTO catalog_state(id,host_epoch,projection_clock) VALUES(1,?,(SELECT COALESCE(MAX(projection_generation),0) FROM catalog_sessions))`, epoch); err != nil {
		return "", err
	}
	return epoch, nil
}

// nextProjectionGenerationTx takes the next value of the host's projection
// clock. Every write of a catalog row's projection takes one, so a generation
// is never reused, even by a row deleted and created again: a session and its
// generation name exactly one projection.
func nextProjectionGenerationTx(tx *sql.Tx) (int64, error) {
	if _, err := catalogHostEpochTx(tx, true); err != nil {
		return 0, err
	}
	var generation int64
	err := tx.QueryRow(`UPDATE catalog_state SET projection_clock=projection_clock+1 WHERE id=1 RETURNING projection_clock`).Scan(&generation)
	return generation, err
}

func catalogEventByDedupeKey(q interface{ QueryRow(string, ...any) *sql.Row }, key string) (CatalogEvent, error) {
	return scanCatalogEvent(q.QueryRow(`SELECT seq,dedupe_key,type,entity_id,payload,created_at FROM catalog_events WHERE dedupe_key=?`, key))
}

func scanCatalogEvent(row rowScanner) (CatalogEvent, error) {
	var event CatalogEvent
	var sequence int64
	var createdAt string
	if err := row.Scan(&sequence, &event.DedupeKey, &event.Type, &event.EntityID, &event.Payload, &createdAt); err != nil {
		return CatalogEvent{}, err
	}
	if sequence < 1 {
		return CatalogEvent{}, fmt.Errorf("invalid catalog sequence %d", sequence)
	}
	parsed, err := parseTimestamp(createdAt)
	if err != nil {
		return CatalogEvent{}, fmt.Errorf("parse catalog event timestamp: %w", err)
	}
	event.Seq = uint64(sequence)
	event.CreatedAt = parsed
	event.Payload = append([]byte(nil), event.Payload...)
	return event, nil
}

func catalogRandomID() (string, error) {
	buffer := make([]byte, 16)
	if _, err := rand.Read(buffer); err != nil {
		return "", err
	}
	return hex.EncodeToString(buffer), nil
}
