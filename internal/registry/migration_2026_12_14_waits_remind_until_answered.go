package registry

import "database/sql"

func init() {
	registerMigration("2026-12-14-waits-remind-until-answered", func(tx *sql.Tx) error {
		if _, err := tx.Exec(`CREATE TABLE IF NOT EXISTS turn_waits (
	session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
	origin_turn TEXT NOT NULL,
	quiet_since_ms INTEGER NOT NULL,
	step INTEGER NOT NULL DEFAULT 0,
	reminders INTEGER NOT NULL DEFAULT 0,
	told_at_ms INTEGER NOT NULL DEFAULT 0,
	told_to TEXT NOT NULL DEFAULT '',
	answered_at_ms INTEGER NOT NULL DEFAULT 0,
	snoozed_at_ms INTEGER NOT NULL DEFAULT 0,
	snoozed_until_ms INTEGER NOT NULL DEFAULT 0,
	snooze_event TEXT NOT NULL DEFAULT '',
	snoozed_by TEXT NOT NULL DEFAULT '',
	PRIMARY KEY (session_id, origin_turn)
)`); err != nil {
			return err
		}
		if _, err := tx.Exec(`CREATE TABLE IF NOT EXISTS conditions (
	project_id TEXT NOT NULL,
	name TEXT NOT NULL,
	signaled_at_ms INTEGER NOT NULL,
	signaled_by TEXT NOT NULL DEFAULT '',
	message TEXT NOT NULL DEFAULT '',
	PRIMARY KEY (project_id, name)
)`); err != nil {
			return err
		}
		found, err := columnExists(tx, "turn_ends", "wait_answered_by")
		if err != nil || !found {
			return err
		}
		if err := dropPresentationTriggers(tx); err != nil {
			return err
		}
		if _, err := tx.Exec(`ALTER TABLE turn_ends DROP COLUMN wait_answered_by`); err != nil {
			return err
		}
		return createPresentationTriggers(tx)
	})
}
