package registry

import (
	"database/sql"
	"slices"
)

func init() {
	registerMigration("2026-12-02-zero-paired-devices-pair-once", recordFirstDevice)
}

func recordFirstDevice(tx *sql.Tx) error {
	present, err := tableColumns(tx, "host_identity")
	if err != nil || len(present) == 0 || slices.Contains(present, "first_device_at") {
		return err
	}
	_, err = tx.Exec(`ALTER TABLE host_identity ADD COLUMN first_device_at TEXT NOT NULL DEFAULT ''`)
	return err
}
