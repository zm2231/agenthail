package registry

import (
	"database/sql"
	"errors"
	"time"
)

func init() {
	registerMigration("2026-11-30-zero-setup-folders-keep-their-lead", carryImplicitLeadsTx)
}

// Leads set on a never-added folder before its first key carried them still
// hold it under implicit:<root>. One refused because the repository has its
// own lead forgets the folder's key, so the folder retries as a first key
// once the clash clears.
func carryImplicitLeadsTx(tx *sql.Tx) error {
	rows, err := tx.Query(`SELECT DISTINCT keys.workspace_root, keys.project_key FROM coordinators lead
		JOIN repository_keys keys ON lead.project_id = 'implicit:' || keys.workspace_root
		WHERE lead.host_id='' AND NOT EXISTS (SELECT 1 FROM projects WHERE added=1 AND workspace_root=keys.workspace_root)
		ORDER BY keys.workspace_root`)
	if err != nil {
		return err
	}
	type keyed struct{ root, key string }
	folders, err := appendRows([]keyed{}, rows, func(row rowScanner) (keyed, error) {
		var folder keyed
		return folder, row.Scan(&folder.root, &folder.key)
	})
	if err != nil {
		return err
	}
	identity, err := hostIdentityTx(tx)
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return err
	}
	at := time.Now().Truncate(time.Millisecond)
	for _, folder := range folders {
		outcome, err := keyProjectTx(tx, ProjectMove{From: implicitProjectID(folder.root), To: folder.key, ChangedAt: at, OriginHost: identity})
		if err != nil {
			return err
		}
		if outcome.Refused != nil {
			if _, err := tx.Exec(`DELETE FROM repository_keys WHERE workspace_root=?`, folder.root); err != nil {
				return err
			}
		}
	}
	return nil
}
