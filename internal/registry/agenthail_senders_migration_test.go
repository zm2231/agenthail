package registry

import (
	"path/filepath"
	"testing"

	"github.com/zm2231/agenthail/internal/surface"
)

func TestTheAgenthailSendersAreKnownOnANewRegistryAndAfterAnUpgrade(t *testing.T) {
	path := filepath.Join(t.TempDir(), "registry.db")
	senders := []string{surface.PersonSessionID, surface.CLISessionID, surface.SystemSessionID}
	old, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	for _, id := range senders {
		if _, err := old.Session(id); err != nil {
			old.Close()
			t.Fatalf("new registry: %s: %v", id, err)
		}
	}
	if _, err := old.db.Exec(`DELETE FROM sessions WHERE id IN (?,?,?)`, senders[0], senders[1], senders[2]); err != nil {
		old.Close()
		t.Fatal(err)
	}
	if _, err := old.db.Exec(`DELETE FROM schema_migrations WHERE name='2026-11-29-zero-setup-the-person-is-always-known'`); err != nil {
		old.Close()
		t.Fatal(err)
	}
	if err := old.Close(); err != nil {
		t.Fatal(err)
	}
	r, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer r.Close()
	for _, id := range senders {
		if _, err := r.Session(id); err != nil {
			t.Fatalf("after upgrade: %s: %v", id, err)
		}
	}
}
