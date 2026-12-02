package registry

import (
	"database/sql"
	"errors"
	"slices"
	"strings"
)

func init() {
	registerMigration("2026-12-02-your-pairings-ask-you-first", allowPairingApprovals)
}

func allowPairingApprovals(tx *sql.Tx) error {
	if err := recordFirstDevice(tx); err != nil {
		return err
	}
	return approvePairings(tx)
}

func recordFirstDevice(tx *sql.Tx) error {
	present, err := tableColumns(tx, "host_identity")
	if err != nil || len(present) == 0 || slices.Contains(present, "first_device_at") {
		return err
	}
	_, err = tx.Exec(`ALTER TABLE host_identity ADD COLUMN first_device_at TEXT NOT NULL DEFAULT ''`)
	return err
}

// SQLite cannot change a CHECK in place, so the table is made again.
func approvePairings(tx *sql.Tx) error {
	var definition string
	err := tx.QueryRow(`SELECT sql FROM sqlite_master WHERE type='table' AND name='approvals'`).Scan(&definition)
	if errors.Is(err, sql.ErrNoRows) || err == nil && strings.Contains(definition, "'pairing'") {
		return nil
	}
	if err != nil {
		return err
	}
	present, err := tableColumns(tx, "approvals")
	if err != nil {
		return err
	}
	columns := strings.Join(present, ",")
	for _, step := range []string{
		`ALTER TABLE approvals RENAME TO approvals_unpaired`,
		schema,
		`INSERT INTO approvals (` + columns + `) SELECT ` + columns + ` FROM approvals_unpaired`,
		`DROP TABLE approvals_unpaired`,
		schema,
	} {
		if _, err := tx.Exec(step); err != nil {
			return err
		}
	}
	return nil
}
