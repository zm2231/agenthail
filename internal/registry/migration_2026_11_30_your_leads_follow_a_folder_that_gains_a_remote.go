package registry

import (
	"database/sql"
	"errors"
	"time"
)

func init() {
	registerMigration("2026-11-30-your-leads-follow-a-folder-that-gains-a-remote", carryKeyedProjectsTx)
}

// Projects keyed before a first key carried anything still hold it under
// their own id.
func carryKeyedProjectsTx(tx *sql.Tx) error {
	rows, err := tx.Query(`SELECT id, project_key FROM projects WHERE added=1 AND joined=0 AND worktree=0 AND project_key!='' ORDER BY id`)
	if err != nil {
		return err
	}
	type keyed struct{ id, key string }
	projects, err := appendRows([]keyed{}, rows, func(row rowScanner) (keyed, error) {
		var project keyed
		return project, row.Scan(&project.id, &project.key)
	})
	if err != nil {
		return err
	}
	identity, err := hostIdentityTx(tx)
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return err
	}
	at := time.Now().Truncate(time.Millisecond)
	for _, project := range projects {
		outcome, err := keyProjectTx(tx, ProjectMove{From: project.id, To: project.key, ChangedAt: at, OriginHost: identity})
		if err != nil {
			return err
		}
		if outcome.Refused != nil {
			if _, err := tx.Exec(`UPDATE projects SET project_key='', repository='' WHERE id=?`, project.id); err != nil {
				return err
			}
		}
	}
	return nil
}
