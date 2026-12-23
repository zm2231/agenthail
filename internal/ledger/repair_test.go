package ledger_test

import (
	"fmt"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/ledger"
)

func addItems(t *testing.T, host syncHost, key string, at time.Time, texts ...string) {
	t.Helper()
	for _, text := range texts {
		if _, err := host.store.Work(ledger.WorkRequest{ProjectKey: key, SessionID: "agent", Action: ledger.WorkAdd, Text: text}, at); err != nil {
			t.Fatal(err)
		}
	}
}

func TestAHostThatAlreadyMixedInARestoredOwnersEventsIsRepaired(t *testing.T) {
	const key = "repo:github.com/example/widget"
	mac, owner := newSyncHost(t), newSyncHost(t)
	at := time.Now().Add(-time.Hour)
	addItems(t, owner, key, at, "one", "two", "three", "four")
	adopt(t, key, mac, owner)
	backup, err := owner.store.LatestSeq(key)
	if err != nil {
		t.Fatal(err)
	}
	addItems(t, owner, key, at.Add(time.Minute), "lost five", "lost six")
	syncOnce(t, key, mac, owner)
	for _, query := range []string{`DELETE FROM ledger_events WHERE seq>?1`, `UPDATE sqlite_sequence SET seq=?1 WHERE name='ledger_events'`} {
		if _, err := owner.db.Exec(query, backup); err != nil {
			t.Fatal(err)
		}
	}
	owner.store.Forget(key)
	addItems(t, owner, key, at.Add(2*time.Minute), "new five", "new six", "new seven", "new eight")
	syncOnce(t, key, mac, owner)

	theirs, err := owner.store.ExportEvents(key, backup, 100)
	if err != nil {
		t.Fatal(err)
	}
	found, err := mac.store.Diverge(key, backup+1, theirs)
	if err != nil {
		t.Fatal(err)
	}
	if !found.OwnerWentBack() || found.PastRepair(time.Now()) != "" {
		t.Fatalf("a restore was not recognized: %+v", found)
	}
	repair := found.Repair()
	if got := fmt.Sprint(len(repair.SetAside), len(repair.Resend)); got != "2 0" {
		t.Fatalf("set aside and resent: %s, want the two lost items and nothing to send", got)
	}
	if err := mac.store.TakeOwnerLog(key, owner.id, repair); err != nil {
		t.Fatal(err)
	}
	syncOnce(t, key, mac, owner)
	sameLedger(t, key, mac, owner)
}

func TestARepairPlannedFromAnOlderLogChangesNothing(t *testing.T) {
	const key = "repo:github.com/example/widget"
	mac, owner := newSyncHost(t), newSyncHost(t)
	addItems(t, owner, key, time.Now(), "one", "two", "three")
	adopt(t, key, mac, owner)
	found, err := mac.store.Diverge(key, 3, nil)
	if err != nil {
		t.Fatal(err)
	}
	addItems(t, owner, key, time.Now(), "four")
	syncOnce(t, key, mac, owner)
	if err := mac.store.TakeOwnerLog(key, owner.id, found.Repair()); err != ledger.ErrLogMoved {
		t.Fatalf("a repair planned before the log grew answered %v", err)
	}
	sameLedger(t, key, mac, owner)
}
