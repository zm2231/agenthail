package registry

import (
	"database/sql"

	"github.com/zm2231/agenthail/internal/surface"
)

// A session already running a later turn when this registry upgrades has ended the wait of its last completed one.
func init() {
	registerMigration("2026-11-30-zoned-out-waits-clear-when-a-session-works-again", func(tx *sql.Tx) error {
		_, err := tx.Exec(`UPDATE session_runtime SET ran_after_completion=1 WHERE active_turn_id NOT IN ('',?) AND active_turn_id<>completed_turn_id`, surface.CompactTurnID)
		return err
	})
}
