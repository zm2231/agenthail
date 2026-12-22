package registry

import "database/sql"

func init() {
	registerMigration("2026-12-22-a-phone-asleep-keeps-its-place", func(tx *sql.Tx) error {
		_, err := tx.Exec(`UPDATE catalog_state SET (events_expired_seq,events_collapsed_seq)=(SELECT COALESCE(MIN(seq),1)-1,COALESCE(MIN(seq),1)-1 FROM catalog_events)`)
		return err
	})
}
