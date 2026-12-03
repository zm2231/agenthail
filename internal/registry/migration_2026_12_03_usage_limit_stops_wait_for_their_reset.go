package registry

import "database/sql"

func init() {
	registerMigration("2026-12-03-usage-limit-stops-wait-for-their-reset", func(tx *sql.Tx) error {
		if _, err := tx.Exec(`UPDATE limit_resumes SET state='waiting' WHERE state NOT IN ('waiting','released')`); err != nil {
			return err
		}
		_, err := tx.Exec(`DELETE FROM project_settings WHERE name='limit-resume'`)
		return err
	})
}
