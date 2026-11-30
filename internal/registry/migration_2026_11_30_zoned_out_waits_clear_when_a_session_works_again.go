package registry

import "database/sql"

func init() {
	registerMigration("2026-11-30-zoned-out-waits-clear-when-a-session-works-again", func(*sql.Tx) error { return nil })
}
