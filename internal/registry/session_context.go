package registry

import (
	"database/sql"
	"errors"
	"time"
)

// sessionStartWindow is how long one start of a session stays claimed.
// Claude runs every configured copy of a hook at once, so the copies of one
// start arrive within this window and a later start of the same kind does not.
const sessionStartWindow = 30 * time.Second

func (r *Registry) ClaimSessionStart(sessionID, key, fingerprint string, now time.Time) (bool, error) {
	at := now.UnixMilli()
	result, err := r.db.Exec(`INSERT INTO session_context(session_id,fingerprint,start_key,delivered_at_ms) VALUES(?,?,?,?)
		ON CONFLICT(session_id) DO UPDATE SET fingerprint=excluded.fingerprint,start_key=excluded.start_key,delivered_at_ms=excluded.delivered_at_ms
		WHERE session_context.start_key!=excluded.start_key OR session_context.delivered_at_ms<=?`,
		sessionID, fingerprint, key, at, at-sessionStartWindow.Milliseconds())
	if err != nil {
		return false, err
	}
	claimed, err := result.RowsAffected()
	return claimed == 1, err
}

type ContextChange int

const (
	ContextCurrent ContextChange = iota
	ContextNew
	ContextChanged
)

func (r *Registry) ClaimContextChange(sessionID, fingerprint string, now time.Time) (ContextChange, error) {
	result, err := r.db.Exec(`INSERT INTO session_context(session_id,fingerprint,delivered_at_ms) VALUES(?,?,?) ON CONFLICT(session_id) DO NOTHING`, sessionID, fingerprint, now.UnixMilli())
	if err != nil {
		return ContextCurrent, err
	}
	if inserted, err := result.RowsAffected(); err != nil || inserted == 1 {
		return ContextNew, err
	}
	result, err = r.db.Exec(`UPDATE session_context SET fingerprint=?,delivered_at_ms=? WHERE session_id=? AND fingerprint!=?`, fingerprint, now.UnixMilli(), sessionID, fingerprint)
	if err != nil {
		return ContextCurrent, err
	}
	if updated, err := result.RowsAffected(); err != nil || updated == 0 {
		return ContextCurrent, err
	}
	return ContextChanged, nil
}

// GivenContext is the card last given to a session: its fingerprint, the
// key Codex holds it under, and when it was last known to be in the
// session's context.
type GivenContext struct {
	Fingerprint string
	Key         string
	At          time.Time
}

func (r *Registry) ContextGiven(sessionID string) (GivenContext, bool, error) {
	var given GivenContext
	var ms int64
	err := r.db.QueryRow(`SELECT fingerprint,context_key,delivered_at_ms FROM session_context WHERE session_id=?`, sessionID).Scan(&given.Fingerprint, &given.Key, &ms)
	if errors.Is(err, sql.ErrNoRows) {
		return GivenContext{}, false, nil
	}
	given.At = time.UnixMilli(ms)
	return given, err == nil, err
}

func (r *Registry) RecordContextGiven(sessionID string, given GivenContext) error {
	_, err := r.db.Exec(`INSERT INTO session_context(session_id,fingerprint,context_key,delivered_at_ms) VALUES(?,?,?,?)
		ON CONFLICT(session_id) DO UPDATE SET fingerprint=excluded.fingerprint,context_key=excluded.context_key,delivered_at_ms=excluded.delivered_at_ms`, sessionID, given.Fingerprint, given.Key, given.At.UnixMilli())
	return err
}

// RulesNone marks a session given no project rules, which differs from one
// that was never told about them.
const RulesNone = "-"

// RulesGiven is the mark of the project rules last given to the session, or,
// when it has none of its own, to the conversation it was forked from, whose
// history it holds; inherited says which.
func (r *Registry) RulesGiven(sessionID string) (mark string, inherited bool, err error) {
	own, err := r.ownRulesGiven(sessionID)
	if err != nil || own != "" {
		return own, false, err
	}
	ancestors, err := r.ForkAncestors(sessionID)
	if err != nil {
		return "", false, err
	}
	for _, ancestor := range ancestors {
		if given, err := r.ownRulesGiven(ancestor.SessionID); err != nil || given != "" {
			return given, given != "", err
		}
	}
	return "", false, nil
}

func (r *Registry) ownRulesGiven(sessionID string) (string, error) {
	var given string
	err := r.read.QueryRow(`SELECT rules_given FROM session_context WHERE session_id=?`, sessionID).Scan(&given)
	if errors.Is(err, sql.ErrNoRows) {
		return "", nil
	}
	return given, err
}

// ClaimRulesGiven records mark as given to a session that has its context
// row, and reports whether this caller moved it from previous, so of the
// hook copies that saw the same change only one tells the session.
func (r *Registry) ClaimRulesGiven(sessionID, previous, mark string) (bool, error) {
	result, err := r.db.Exec(`UPDATE session_context SET rules_given=? WHERE session_id=? AND rules_given IN (?,'')`, mark, sessionID, previous)
	if err != nil {
		return false, err
	}
	claimed, err := result.RowsAffected()
	return claimed == 1, err
}
