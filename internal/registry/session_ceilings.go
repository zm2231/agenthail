package registry

import (
	"bytes"
	"database/sql"
	"encoding/json"
)

const sessionCeilingOf = `COALESCE((SELECT c.ceiling FROM session_ceilings c WHERE c.session_id=?), '{}')`

func bounded(ceiling json.RawMessage) bool {
	trimmed := bytes.TrimSpace(ceiling)
	return len(trimmed) > 0 && !bytes.Equal(trimmed, []byte("{}")) && !bytes.Equal(trimmed, []byte("null"))
}

// SessionCeiling is the session's recorded ceiling; {} is unbounded, as for every session a person starts.
func (r *Registry) SessionCeiling(sessionID string) (json.RawMessage, error) {
	var ceiling string
	err := r.read.QueryRow(`SELECT `+sessionCeilingOf, sessionID).Scan(&ceiling)
	return json.RawMessage(ceiling), err
}

// A fork may do no more than its source; a fork that has its own ceiling keeps it.
func inheritForkCeilingTx(tx *sql.Tx, sessionID string) error {
	_, err := tx.Exec(`INSERT INTO session_ceilings(session_id,ceiling)
		SELECT s.id,c.ceiling FROM sessions s JOIN session_ceilings c ON c.session_id=s.forked_from WHERE s.id=? AND s.forked_from<>''
		ON CONFLICT(session_id) DO NOTHING`, sessionID)
	return err
}
