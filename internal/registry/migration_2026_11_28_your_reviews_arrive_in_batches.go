package registry

import "database/sql"

func init() {
	registerMigration("2026-11-28-your-reviews-arrive-in-batches", func(tx *sql.Tx) error {
		_, err := tx.Exec(`DROP TABLE IF EXISTS work_review_pushes`)
		return err
	})
}
