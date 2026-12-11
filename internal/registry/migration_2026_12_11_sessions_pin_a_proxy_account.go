package registry

import "database/sql"

func init() {
	registerMigration("2026-12-11-sessions-pin-a-proxy-account", func(tx *sql.Tx) error {
		_, err := tx.Exec(`CREATE TABLE IF NOT EXISTS session_accounts (
	session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
	pin TEXT NOT NULL
)`)
		return err
	})
}
