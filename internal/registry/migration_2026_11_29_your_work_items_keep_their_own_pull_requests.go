package registry

import "database/sql"

func init() {
	registerMigration("2026-11-29-your-work-items-keep-their-own-pull-requests", func(tx *sql.Tx) error {
		if _, err := tx.Exec(`UPDATE session_prs SET item_id='',item_from='' WHERE unlinked=1`); err != nil {
			return err
		}
		_, err := tx.Exec(`INSERT OR IGNORE INTO session_pr_items_unkeyed(session_id,repo,number) SELECT session_id,repo,number FROM session_prs WHERE item_id<>''`)
		return err
	})
}
