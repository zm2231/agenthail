package registry

import "database/sql"

func init() {
	registerMigration("2026-12-08-a-new-item-shows-its-past-repeats", func(tx *sql.Tx) error {
		_, err := tx.Exec(`CREATE TABLE IF NOT EXISTS ledger_vectors (
	project_key TEXT NOT NULL,
	item_id TEXT NOT NULL,
	part TEXT NOT NULL,
	model TEXT NOT NULL,
	digest TEXT NOT NULL,
	vector BLOB NOT NULL,
	PRIMARY KEY(project_key, item_id, part)
) WITHOUT ROWID`)
		return err
	})
}
