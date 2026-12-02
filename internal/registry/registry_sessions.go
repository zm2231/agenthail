package registry

import (
	"database/sql"
	"encoding/json"
	"fmt"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
	_ "modernc.org/sqlite"
)

func (r *Registry) RecordObservedSession(s surface.Session) error {
	tx, err := r.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	revealed, err := registerSessionTx(tx, s)
	if err != nil {
		return err
	}
	if err := tx.Commit(); err != nil {
		return err
	}
	if revealed {
		r.signalChange(ChangeSessions)
	}
	return nil
}

func registerSessionTx(tx *sql.Tx, s surface.Session) (bool, error) {
	revealed, err := registerSessionRowTx(tx, s)
	if err != nil {
		return false, err
	}
	return revealed, bindClaimedCredentialTx(tx, s.ID, time.Now())
}

// registerSessionRowTx reports whether the row is newly local: recorded for the
// first time, or taken from a paired host that no longer serves it.
func registerSessionRowTx(tx *sql.Tx, s surface.Session) (bool, error) {
	if s.RuntimeKind == "" {
		return false, fmt.Errorf("register session %s: no runtime kind", s.ID)
	}
	var owner string
	err := tx.QueryRow(`SELECT host_id FROM sessions WHERE id=?`, s.ID).Scan(&owner)
	if err != nil && err != sql.ErrNoRows {
		return false, err
	}
	revealed := err == sql.ErrNoRows || owner != ""
	if owner != "" {
		if err := releaseUnservedHostRowTx(tx, s.ID, owner); err != nil {
			return false, err
		}
	}
	if s.HolderPID > 0 {
		_, err := tx.Exec(`INSERT INTO sessions (id,surface,name,cwd,status,transcript,has_local,source,runtime_kind,updated_at)
			VALUES (?,?,?,?,?,?,?,?,?,datetime('now')) ON CONFLICT(id) DO NOTHING`,
			s.ID, string(s.Surface), s.Name, s.Cwd, string(s.Status), s.Transcript, b2i(s.HasLocal), s.Source, string(s.RuntimeKind))
		return revealed, err
	}
	if _, err := tx.Exec(sessionUpsertSQL, sessionWriteValues(s)...); err != nil {
		return false, err
	}
	if err := inheritForkCeilingTx(tx, s.ID); err != nil {
		return false, err
	}
	if s.Runtime != nil {
		if err := upsertSessionRuntimeTx(tx, s); err != nil {
			return false, err
		}
	}
	return revealed, releaseClaudePIDsTx(tx, s)
}

func upsertSessionRuntimeTx(tx *sql.Tx, s surface.Session) error {
	location, err := json.Marshal(s.Runtime.Location)
	if err != nil {
		return err
	}
	_, err = tx.Exec(`INSERT INTO session_runtime(session_id,runtime_launcher,runtime_location,runtime_focusable,updated_at) VALUES(?,?,?,?,datetime('now')) ON CONFLICT(session_id) DO UPDATE SET runtime_launcher=excluded.runtime_launcher,runtime_location=excluded.runtime_location,runtime_focusable=excluded.runtime_focusable,updated_at=datetime('now')`, s.ID, string(s.Runtime.Launcher), location, b2i(s.Runtime.Focusable))
	return err
}

// A Claude process holds one conversation, so a row that takes its pid takes
// it from any other row.
const releaseClaudePIDSQL = `UPDATE sessions SET pid=0,pid_identity='',bridge='',updated_at=datetime('now') WHERE surface=? AND pid=? AND pid>0 AND id<>?`

func releaseClaudePIDsTx(tx *sql.Tx, s surface.Session) error {
	if s.Surface != surface.KindClaude {
		return nil
	}
	pids := make([]int, 0, 1+len(s.Holders))
	if s.PID > 0 {
		pids = append(pids, s.PID)
	}
	for _, holder := range s.Holders {
		pids = append(pids, holder.PID)
	}
	for _, pid := range pids {
		if _, err := tx.Exec(releaseClaudePIDSQL, string(surface.KindClaude), pid, s.ID); err != nil {
			return err
		}
	}
	return nil
}
