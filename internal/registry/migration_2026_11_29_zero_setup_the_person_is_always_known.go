package registry

import (
	"database/sql"

	"github.com/zm2231/agenthail/internal/surface"
)

func init() {
	registerMigration("2026-11-29-zero-setup-the-person-is-always-known", ensureAgenthailSenders)
}

// ensureAgenthailSenders gives the person, the Agenthail CLI and Agenthail
// itself their session rows from the start, so every check that looks a
// sender up finds them before they have sent anything.
func ensureAgenthailSenders(tx *sql.Tx) error {
	for _, id := range []string{surface.PersonSessionID, surface.CLISessionID, surface.SystemSessionID} {
		sender, _ := surface.AgenthailSender(id, "")
		if _, err := tx.Exec(`INSERT OR IGNORE INTO sessions(id,surface,name,status,runtime_kind) VALUES(?,?,?,?,?)`, sender.ID, string(sender.Surface), sender.Name, string(sender.Status), string(sender.RuntimeKind)); err != nil {
			return err
		}
	}
	return nil
}
