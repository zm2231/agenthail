package registry

import "database/sql"

func init() {
	registerMigration("2026-12-14-wakeups-scheduled-for-sessions", func(tx *sql.Tx) error {
		if _, err := tx.Exec(`CREATE TABLE IF NOT EXISTS wakeups (
	id INTEGER PRIMARY KEY AUTOINCREMENT,
	source_session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
	target_session_id TEXT NOT NULL,
	message TEXT NOT NULL DEFAULT '',
	due_at_ms INTEGER NOT NULL,
	created_at_ms INTEGER NOT NULL,
	claimed_at_ms INTEGER NOT NULL DEFAULT 0,
	fired_at_ms INTEGER NOT NULL DEFAULT 0,
	cancelled_at_ms INTEGER NOT NULL DEFAULT 0,
	outcome TEXT NOT NULL DEFAULT ''
)`); err != nil {
			return err
		}
		_, err := tx.Exec(`CREATE INDEX IF NOT EXISTS wakeups_pending ON wakeups(due_at_ms) WHERE fired_at_ms=0 AND cancelled_at_ms=0`)
		return err
	})
}
