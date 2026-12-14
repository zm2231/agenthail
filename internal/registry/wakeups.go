package registry

import (
	"errors"
	"time"
)

const WakeupsPendingLimit = 50

var (
	ErrWakeupsFull     = errors.New("too many wakeups pending")
	ErrWakeupNotFound  = errors.New("no pending wakeup has that id")
	ErrWakeupNotYours  = errors.New("the wakeup was set by another session for another session")
	wakeupColumns      = `id,source_session_id,target_session_id,message,due_at_ms,created_at_ms,fired_at_ms,cancelled_at_ms,outcome`
	wakeupPendingWhere = `fired_at_ms=0 AND cancelled_at_ms=0`
)

type Wakeup struct {
	ID        int64     `json:"id"`
	Source    string    `json:"source"`
	Target    string    `json:"target"`
	Message   string    `json:"message,omitempty"`
	Due       time.Time `json:"due"`
	Created   time.Time `json:"created"`
	Fired     time.Time `json:"fired,omitzero"`
	Cancelled time.Time `json:"cancelled,omitzero"`
	Outcome   string    `json:"outcome,omitempty"`
}

func (r *Registry) AddWakeup(w Wakeup) (Wakeup, error) {
	tx, err := r.db.Begin()
	if err != nil {
		return Wakeup{}, err
	}
	defer tx.Rollback()
	var pending int
	if err := tx.QueryRow(`SELECT COUNT(*) FROM wakeups WHERE source_session_id=? AND `+wakeupPendingWhere, w.Source).Scan(&pending); err != nil {
		return Wakeup{}, err
	}
	if pending >= WakeupsPendingLimit {
		return Wakeup{}, ErrWakeupsFull
	}
	result, err := tx.Exec(`INSERT INTO wakeups(source_session_id,target_session_id,message,due_at_ms,created_at_ms) VALUES(?,?,?,?,?)`,
		w.Source, w.Target, w.Message, w.Due.UnixMilli(), w.Created.UnixMilli())
	if err != nil {
		return Wakeup{}, err
	}
	if w.ID, err = result.LastInsertId(); err != nil {
		return Wakeup{}, err
	}
	return w, tx.Commit()
}

func (r *Registry) PendingWakeups(sessionID string) ([]Wakeup, error) {
	return r.wakeups(`SELECT `+wakeupColumns+` FROM wakeups WHERE (source_session_id=? OR target_session_id=?) AND `+wakeupPendingWhere+` ORDER BY due_at_ms, id`, sessionID, sessionID)
}

func (r *Registry) DueWakeups(now time.Time) ([]Wakeup, error) {
	return r.wakeups(`SELECT `+wakeupColumns+` FROM wakeups INDEXED BY wakeups_pending WHERE due_at_ms<=? AND `+wakeupPendingWhere+` ORDER BY due_at_ms, id`, now.UnixMilli())
}

func (r *Registry) Wakeup(id int64) (Wakeup, error) {
	found, err := r.wakeups(`SELECT `+wakeupColumns+` FROM wakeups WHERE id=?`, id)
	if err != nil {
		return Wakeup{}, err
	}
	if len(found) == 0 {
		return Wakeup{}, ErrWakeupNotFound
	}
	return found[0], nil
}

func (r *Registry) CancelWakeup(id int64, by string, at time.Time) (Wakeup, error) {
	w, err := r.Wakeup(id)
	if err != nil {
		return Wakeup{}, err
	}
	if w.Source != by && w.Target != by {
		return Wakeup{}, ErrWakeupNotYours
	}
	result, err := r.db.Exec(`UPDATE wakeups SET cancelled_at_ms=? WHERE id=? AND `+wakeupPendingWhere, at.UnixMilli(), id)
	if err != nil {
		return Wakeup{}, err
	}
	if changed, err := result.RowsAffected(); err != nil || changed != 1 {
		if err == nil {
			err = ErrWakeupNotFound
		}
		return Wakeup{}, err
	}
	w.Cancelled = at
	return w, nil
}

// FinishWakeup is false when the wakeup had already fired or been cancelled.
func (r *Registry) FinishWakeup(id int64, at time.Time, outcome string) (bool, error) {
	result, err := r.db.Exec(`UPDATE wakeups SET fired_at_ms=?, outcome=? WHERE id=? AND `+wakeupPendingWhere, at.UnixMilli(), outcome, id)
	if err != nil {
		return false, err
	}
	changed, err := result.RowsAffected()
	return changed == 1, err
}

func (r *Registry) wakeups(query string, args ...any) ([]Wakeup, error) {
	rows, err := r.read.Query(query, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []Wakeup
	for rows.Next() {
		var w Wakeup
		var due, created, fired, cancelled int64
		if err := rows.Scan(&w.ID, &w.Source, &w.Target, &w.Message, &due, &created, &fired, &cancelled, &w.Outcome); err != nil {
			return nil, err
		}
		w.Due, w.Created = time.UnixMilli(due).UTC(), time.UnixMilli(created).UTC()
		w.Fired, w.Cancelled = unixMilliOrZero(fired), unixMilliOrZero(cancelled)
		out = append(out, w)
	}
	return out, rows.Err()
}
