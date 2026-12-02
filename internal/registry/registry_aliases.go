package registry

import (
	"database/sql"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/surface"
	_ "modernc.org/sqlite"
)

func (r *Registry) LookupAlias(name string) (string, error) {
	var sid string
	err := r.read.QueryRow(`SELECT session_id FROM aliases WHERE name = ?`, name).Scan(&sid)
	return sid, err
}

func (r *Registry) SetAlias(name, sessionID string) error {
	tx, err := r.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if err := setAliasTx(tx, name, sessionID, r.now()); err != nil {
		return err
	}
	return r.commitAliases(tx)
}

func (r *Registry) commitAliases(tx *sql.Tx) error {
	if err := tx.Commit(); err != nil {
		return err
	}
	r.signalChange(ChangeAliases)
	return nil
}

type AliasTakenError struct {
	Name  string
	Owner string
}

func (e AliasTakenError) Error() string {
	return fmt.Sprintf("alias %q is already assigned to session %q", e.Name, e.Owner)
}

func setAliasTx(tx *sql.Tx, name, sessionID string, now time.Time) error {
	if strings.EqualFold(name, LeadAlias) {
		return ErrReservedAlias
	}
	var current string
	err := tx.QueryRow(`SELECT name FROM aliases WHERE session_id=?`, sessionID).Scan(&current)
	if err != nil && err != sql.ErrNoRows {
		return err
	}
	if current == name {
		return nil
	}
	for _, held := range []string{name, current} {
		if held == "" {
			continue
		}
		if coordinated, err := coordinatorNamedTx(tx, held); err != nil {
			return err
		} else if coordinated {
			return CoordinatorAliasError{Name: held}
		}
	}
	if err := aliasReservedTx(tx, name, "", now); err != nil {
		return err
	}
	return bindAliasTx(tx, name, sessionID)
}

func bindAliasTx(tx *sql.Tx, name, sessionID string) error {
	if strings.EqualFold(name, LeadAlias) {
		return ErrReservedAlias
	}
	var owner string
	err := tx.QueryRow(`SELECT session_id FROM aliases WHERE name=?`, name).Scan(&owner)
	if err != nil && err != sql.ErrNoRows {
		return err
	}
	if err == nil && owner != sessionID {
		return AliasTakenError{Name: name, Owner: owner}
	}
	if err := arrivingAliasTx(tx, name, sessionID); err != nil {
		return err
	}
	if _, err := tx.Exec(`DELETE FROM aliases WHERE session_id = ?`, sessionID); err != nil {
		return err
	}
	_, err = tx.Exec(`INSERT INTO aliases (name,session_id) VALUES (?,?)`, name, sessionID)
	return err
}

func (r *Registry) ReserveGeneratedAlias(sessionID, base string) (string, error) {
	tx, err := r.db.Begin()
	if err != nil {
		return "", err
	}
	defer tx.Rollback()
	var existing string
	if err := tx.QueryRow(`SELECT name FROM aliases WHERE session_id=?`, sessionID).Scan(&existing); err == nil {
		return existing, tx.Commit()
	} else if err != sql.ErrNoRows {
		return "", err
	}
	base = generatedAliasCharacters.ReplaceAllString(strings.ToLower(base), "-")
	base = strings.Trim(base, "- ")
	if base == "" {
		base = "agent"
	}
	for n := 0; n < 1000; n++ {
		candidate := base
		if n > 0 {
			candidate = fmt.Sprintf("%s-%d", base, n+1)
		}
		if candidate == LeadAlias {
			continue
		}
		if coordinated, err := coordinatorNamedTx(tx, candidate); err != nil {
			return "", err
		} else if coordinated {
			continue
		}
		var reserved AliasReservedError
		if err := aliasReservedTx(tx, candidate, "", r.now()); errors.As(err, &reserved) {
			continue
		} else if err != nil {
			return "", err
		}
		var arriving MoveInReservedError
		if err := arrivingAliasTx(tx, candidate, sessionID); errors.As(err, &arriving) {
			continue
		} else if err != nil {
			return "", err
		}
		if _, err := tx.Exec(`INSERT INTO aliases(name,session_id) VALUES(?,?)`, candidate, sessionID); err == nil {
			return candidate, r.commitAliases(tx)
		} else if !strings.Contains(strings.ToLower(err.Error()), "unique") {
			return "", fmt.Errorf("reserve generated alias %q: %w", candidate, err)
		}
	}
	return "", fmt.Errorf("reserve generated alias: exhausted candidates for %q", base)
}

type AliasRow struct {
	Name      string
	SessionID string
}

func (r *Registry) ListAliases() ([]AliasRow, error) {
	rows, err := r.read.Query(`SELECT name, session_id FROM aliases ORDER BY name`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []AliasRow
	for rows.Next() {
		var a AliasRow
		if err := rows.Scan(&a.Name, &a.SessionID); err == nil {
			out = append(out, a)
		}
	}
	return out, rows.Err()
}

func (r *Registry) ReverseAlias(sessionID string) (string, error) {
	var name string
	err := r.read.QueryRow(`SELECT name FROM aliases WHERE session_id = ?`, sessionID).Scan(&name)
	return name, err
}

func (r *Registry) ReplyTarget(sessionID string) (string, error) {
	target, _, err := r.addressParts(sessionID)
	return target, err
}

// Address never uses the session's title: a session can set its title to
// anything, including another sender's label.
func (r *Registry) Address(sessionID string) (string, error) {
	target, hostName, err := r.addressParts(sessionID)
	if err != nil || target != "" {
		return target, err
	}
	return hosts.Qualify(hostName, sessionID), nil
}

func (r *Registry) addressParts(sessionID string) (target, hostName string, err error) {
	var alias, hostAlias string
	err = r.read.QueryRow(`SELECT `+senderAddressColumns+`
		FROM sessions s LEFT JOIN hosts h ON h.host_id=s.host_id WHERE s.id=? AND s.runtime_kind<>?`, sessionID, string(surface.RuntimeOperator)).Scan(&alias, &hostName, &hostAlias)
	switch {
	case errors.Is(err, sql.ErrNoRows):
		return "", "", nil
	case err != nil:
		return "", "", err
	}
	return replyTargetOf(alias, hostName, hostAlias), hostName, nil
}

const senderAddressColumns = `CASE WHEN s.host_id='' THEN COALESCE((SELECT a.name FROM aliases a WHERE a.session_id=s.id),'') ELSE '' END,
		COALESCE(h.name,''),
		COALESCE((SELECT json_extract(cs.projection_fingerprint,'$.alias') FROM catalog_sessions cs WHERE cs.session_id=s.id AND json_valid(cs.projection_fingerprint)),'')`

func replyTargetOf(alias, hostName, hostAlias string) string {
	switch {
	case alias != "":
		return "@" + alias
	case hostName != "" && hostAlias != "":
		return hostName + "::@" + hostAlias
	}
	return ""
}

type AliasMovedError struct {
	Name    string
	Current string
}

func (e AliasMovedError) Error() string {
	if e.Current == "" {
		return fmt.Sprintf("@%s no longer names this session", e.Name)
	}
	return fmt.Sprintf("@%s no longer names this session; it is @%s now", e.Name, e.Current)
}

// RemoveSessionAlias drops the session's name, if it has one, and returns
// it. A non-empty expected removes the name only while it is still expected.
func (r *Registry) RemoveSessionAlias(sessionID, expected string) (string, error) {
	tx, err := r.db.Begin()
	if err != nil {
		return "", err
	}
	defer tx.Rollback()
	var name string
	err = tx.QueryRow(`SELECT name FROM aliases WHERE session_id = ?`, sessionID).Scan(&name)
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return "", err
	}
	if expected != "" && name != expected {
		return "", AliasMovedError{Name: expected, Current: name}
	}
	if name == "" {
		return "", nil
	}
	if coordinated, err := coordinatorNamedTx(tx, name); err != nil {
		return "", err
	} else if coordinated {
		return "", CoordinatorAliasError{Name: name}
	}
	if _, err := tx.Exec(`DELETE FROM aliases WHERE name = ?`, name); err != nil {
		return "", err
	}
	return name, r.commitAliases(tx)
}

func (r *Registry) RemoveAlias(name string) error {
	tx, err := r.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if coordinated, err := coordinatorNamedTx(tx, name); err != nil {
		return err
	} else if coordinated {
		return CoordinatorAliasError{Name: name}
	}
	res, err := tx.Exec(`DELETE FROM aliases WHERE name = ?`, name)
	if err != nil {
		return err
	}
	if n, _ := res.RowsAffected(); n != 1 {
		return fmt.Errorf("alias %q does not exist", name)
	}
	return r.commitAliases(tx)
}

// A paired host's session alias lives only in that host's catalog row.
func (r *Registry) SessionLabel(sessionID string) (alias, name string, err error) {
	if _, local, qualified := hosts.Split(sessionID); qualified {
		sessionID = local
	}
	err = r.read.QueryRow(`SELECT COALESCE((SELECT a.name FROM aliases a WHERE a.session_id=s.id),json_extract(cs.projection_fingerprint,'$.alias'),''),s.name
		FROM sessions s LEFT JOIN catalog_sessions cs ON cs.session_id=s.id WHERE s.id=?`, sessionID).Scan(&alias, &name)
	return alias, name, err
}

type SenderIdentity struct {
	ID      string
	Surface surface.SurfaceKind
	Title   string
	Target  string
	Address string
}

func (r *Registry) SenderIdentities() ([]SenderIdentity, error) {
	rows, err := r.read.Query(`SELECT s.id, s.surface, s.name, `+senderAddressColumns+`
		FROM sessions s LEFT JOIN hosts h ON h.host_id=s.host_id WHERE s.runtime_kind<>?`, string(surface.RuntimeOperator))
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var identities []SenderIdentity
	for rows.Next() {
		var identity SenderIdentity
		var kind, alias, hostName, hostAlias string
		if err := rows.Scan(&identity.ID, &kind, &identity.Title, &alias, &hostName, &hostAlias); err != nil {
			return nil, err
		}
		identity.Surface = surface.SurfaceKind(kind)
		identity.Target = replyTargetOf(alias, hostName, hostAlias)
		identity.Address = identity.Target
		if identity.Address == "" {
			identity.Address = hosts.Qualify(hostName, identity.ID)
		}
		identities = append(identities, identity)
	}
	return identities, rows.Err()
}
