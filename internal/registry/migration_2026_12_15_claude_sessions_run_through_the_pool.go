package registry

import "database/sql"

func init() {
	registerMigration("2026-12-15-claude-sessions-run-through-the-pool", func(tx *sql.Tx) error {
		_, err := tx.Exec(`CREATE TABLE IF NOT EXISTS claude_pool (
	id INTEGER PRIMARY KEY CHECK (id = 1),
	proxy TEXT NOT NULL, url TEXT NOT NULL, client_key TEXT NOT NULL,
	enabled INTEGER NOT NULL,
	changed_at_ms INTEGER NOT NULL, origin_host TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS session_launches (
	session_id TEXT PRIMARY KEY,
	proxy TEXT NOT NULL, why TEXT NOT NULL,
	at_ms INTEGER NOT NULL
);
DROP TRIGGER IF EXISTS session_launches_session_gone;
CREATE TRIGGER session_launches_session_gone AFTER DELETE ON sessions
BEGIN
	DELETE FROM session_launches WHERE session_id=OLD.id;
END;`)
		return err
	})
}
