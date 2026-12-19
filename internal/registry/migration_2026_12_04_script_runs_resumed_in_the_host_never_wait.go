package registry

import "database/sql"

// A script's `claude -p` run whose result was taken for a wait could be answered, and the answer resumed it in the
// Claude host; it is still the script's run, so the wait it raised and the turn stops it carried are dropped.
func init() {
	registerMigration("2026-12-04-script-runs-resumed-in-the-host-never-wait", func(tx *sql.Tx) error {
		resumed := `SELECT s.id FROM sessions s WHERE s.entrypoint LIKE 'sdk-%' AND s.runtime_kind='claude-host' AND s.source<>'agenthail'
			AND NOT EXISTS (SELECT 1 FROM session_origins o WHERE o.session_id=s.id)`
		if _, err := tx.Exec(`DELETE FROM turn_judgments WHERE session_id IN (` + resumed + `)`); err != nil {
			return err
		}
		if _, err := tx.Exec(`DELETE FROM limit_resumes WHERE session_id IN (` + resumed + `)`); err != nil {
			return err
		}
		_, err := tx.Exec(`UPDATE catalog_sessions SET waiting_on='',usage_limit='',turn_stop=''
			WHERE (waiting_on<>'' OR usage_limit<>'' OR turn_stop<>'') AND session_id IN (` + resumed + `)`)
		return err
	})
}
