package registry

import "database/sql"

func init() {
	registerMigration("2026-11-29-your-two-copies-of-a-pull-request-say-which-is-newer", func(tx *sql.Tx) error {
		_, err := tx.Exec(`UPDATE session_prs SET read_changed_at_ms=last_read_at_ms`)
		return err
	})
}
