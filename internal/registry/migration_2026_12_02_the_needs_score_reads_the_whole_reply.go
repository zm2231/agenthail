package registry

import "database/sql"

func init() {
	registerMigration("2026-12-02-the-needs-score-reads-the-whole-reply", func(tx *sql.Tx) error {
		found, err := columnExists(tx, "turn_judgments", "needs_tail")
		if err != nil || !found {
			return err
		}
		if err := dropPresentationTriggers(tx); err != nil {
			return err
		}
		if _, err := tx.Exec(`ALTER TABLE turn_judgments DROP COLUMN needs_tail`); err != nil {
			return err
		}
		return createPresentationTriggers(tx)
	})
}
