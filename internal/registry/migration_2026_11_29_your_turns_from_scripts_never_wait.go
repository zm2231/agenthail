package registry

import "database/sql"

func init() {
	registerMigration("2026-11-29-your-turns-from-scripts-never-wait", func(tx *sql.Tx) error {
		if err := dropScriptedJudgments(tx, ""); err != nil {
			return err
		}
		scripted := `SELECT s.id FROM sessions s WHERE ` + scriptedRun("s.entrypoint", "s.runtime_kind", "s.id")
		if _, err := tx.Exec(`DELETE FROM limit_resumes WHERE session_id IN (` + scripted + `)`); err != nil {
			return err
		}
		_, err := tx.Exec(`UPDATE catalog_sessions SET waiting_on='',usage_limit='',turn_stop=''
			WHERE (waiting_on<>'' OR usage_limit<>'' OR turn_stop<>'') AND session_id IN (` + scripted + `)`)
		return err
	})
}
