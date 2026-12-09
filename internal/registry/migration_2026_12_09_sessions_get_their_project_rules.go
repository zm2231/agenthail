package registry

import "database/sql"

func init() {
	registerMigration("2026-12-09-sessions-get-their-project-rules", func(tx *sql.Tx) error {
		if err := ensureColumn(tx, "project_settings", "changed_by", `TEXT NOT NULL DEFAULT ''`); err != nil {
			return err
		}
		return ensureColumn(tx, "session_context", "rules_given", `TEXT NOT NULL DEFAULT ''`)
	})
}
