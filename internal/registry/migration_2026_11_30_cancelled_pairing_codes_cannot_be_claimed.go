package registry

import (
	"database/sql"
	"strings"
)

func init() {
	registerMigration("2026-11-30-cancelled-pairing-codes-cannot-be-claimed", func(tx *sql.Tx) error {
		_, err := tx.Exec(`UPDATE device_pairings SET kind=? WHERE kind='' AND consumed_at='' AND cancelled_at=''
			AND ','||scopes||',' NOT LIKE ? AND scopes<>?`, phoneCodeKind, "%,"+HostScope+",%", strings.Join(BrowserScopes, ","))
		return err
	})
}
