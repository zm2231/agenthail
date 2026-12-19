package registry

import "database/sql"

func init() {
	registerMigration("2026-12-01-relays-that-fail-say-so", func(tx *sql.Tx) error {
		return ensureColumn(tx, "routes", "failed", `INTEGER NOT NULL DEFAULT 0`)
	})
}
