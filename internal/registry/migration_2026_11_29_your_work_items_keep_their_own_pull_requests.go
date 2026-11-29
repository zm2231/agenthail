package registry

import "database/sql"

func init() {
	registerMigration("2026-11-29-your-work-items-keep-their-own-pull-requests", func(tx *sql.Tx) error {
		_, err := tx.Exec(`UPDATE session_prs SET item_id='',item_from='' WHERE unlinked=1`)
		return err
	})
}
