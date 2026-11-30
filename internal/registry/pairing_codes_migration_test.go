package registry

import (
	"errors"
	"path/filepath"
	"testing"
	"time"
)

func TestAPhoneCodeShownBeforeAnUpgradeIsReplacedByTheNextOne(t *testing.T) {
	path := filepath.Join(t.TempDir(), "registry.db")
	old, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	phone, err := old.CreateDevicePairing("iPhone", []string{"read", "control"}, 5*time.Minute)
	if err != nil {
		old.Close()
		t.Fatal(err)
	}
	invite, err := old.CreateDevicePairing("Agenthail host", []string{"read", "control", HostScope}, 5*time.Minute)
	if err != nil {
		old.Close()
		t.Fatal(err)
	}
	login, err := old.CreateDevicePairing("Browser", BrowserScopes, 5*time.Minute)
	if err != nil {
		old.Close()
		t.Fatal(err)
	}
	if _, err := old.db.Exec(`DELETE FROM schema_migrations WHERE name='2026-11-30-cancelled-pairing-codes-cannot-be-claimed'`); err != nil {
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

	if _, err := r.IssuePairingCode("iPhone", []string{"control", "read"}, 5*time.Minute); err != nil {
		t.Fatal(err)
	}
	if _, _, err := r.CompleteDevicePairing(phone.Secret, "Late iPhone", ""); !errors.Is(err, ErrPairingCancelled) {
		t.Fatalf("claim of the code shown before the upgrade err=%v, want it replaced", err)
	}
	for _, still := range []DevicePairing{invite, login} {
		status, err := r.PairingStatus(still.ID)
		if err != nil || status.State != PairingPending {
			t.Fatalf("code with scopes %v status=%+v err=%v, want it still pending", still.Scopes, status, err)
		}
	}
}
