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
	rewindOwner(t, owner, backup, key)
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

func TestARepairedHostSeesEventsTheOwnerWritesBeforeTheFirstLostPosition(t *testing.T) {
	const key, other = "repo:github.com/example/widget", "repo:github.com/example/other"
	mac, owner := newSyncHost(t), newSyncHost(t)
	at := time.Now().Add(-time.Hour)
	addItems(t, owner, key, at, "one", "two", "three")
	adopt(t, key, mac, owner)
	backup, err := owner.store.LatestSeq(key)
	if err != nil {
		t.Fatal(err)
	}
	addItems(t, owner, other, at, "in between")
	addItems(t, owner, key, at, "lost")
	syncOnce(t, key, mac, owner)
	rewindOwner(t, owner, backup, key, other)
	found, err := mac.store.Diverge(key, backup+2, nil)
	if err != nil {
		t.Fatal(err)
	}
	if err := mac.store.TakeOwnerLog(key, owner.id, found.Repair()); err != nil {
		t.Fatal(err)
	}
	addItems(t, owner, key, at, "new")
	syncOnce(t, key, mac, owner)
	sameLedger(t, key, mac, owner)
}

func TestARepairStopsWhenAnEventNamingALostIDIsRecordedMeanwhile(t *testing.T) {
	const key = "repo:github.com/example/widget"
	mac, owner := newSyncHost(t), newSyncHost(t)
	addItems(t, owner, key, time.Now(), "one", "two", "three")
	adopt(t, key, mac, owner)
	found, err := mac.store.Diverge(key, 3, nil)
	if err != nil {
		t.Fatal(err)
	}
	repair := found.Repair()
	if _, err := mac.store.AppendEvent(ledger.Event{ProjectKey: key, Type: ledger.EventWorkComment, Payload: []byte(`{"itemId":"widget-W3","text":"late"}`)}); err != nil {
		t.Fatal(err)
	}
	if err := mac.store.TakeOwnerLog(key, owner.id, repair); err != ledger.ErrLogMoved {
		t.Fatalf("the repair went on past an event naming a lost item: %v", err)
	}
	if found, err = mac.store.Diverge(key, 3, nil); err != nil {
		t.Fatal(err)
	}
	if again := found.Repair(); len(again.SetAside) != 2 {
		t.Fatalf("the next repair sets aside %d events, want the item and the comment on it", len(again.SetAside))
	}
}

func TestASortAskedBeforeARepairIsNotFiledAfterIt(t *testing.T) {
	const key = "repo:github.com/example/widget"
	mac, owner := newSyncHost(t), newSyncHost(t)
	at := time.Now().Add(-time.Hour)
	addItems(t, owner, key, at, "one", "two")
	adopt(t, key, mac, owner)
	backup, err := owner.store.LatestSeq(key)
	if err != nil {
		t.Fatal(err)
	}
	old, _, err := owner.store.EnsureGoal(key, "infrastructure", "agent")
	if err != nil {
		t.Fatal(err)
	}
	syncOnce(t, key, mac, owner)
	capture(t, mac.store, key, "claude-prompt:1", "finish the storage migration")
	rewindOwner(t, owner, backup, key)
	found, err := mac.store.Diverge(key, backup+1, nil)
	if err != nil {
		t.Fatal(err)
	}
	if err := mac.store.TakeOwnerLog(key, owner.id, found.Repair()); err != nil {
		t.Fatal(err)
	}
	again, _, err := owner.store.EnsureGoal(key, "infrastructure", "agent")
	if err != nil || again.ID != old.ID {
		t.Fatalf("the recreated goal is %s, want the lost one's id %s: %v", again.ID, old.ID, err)
	}
	syncOnce(t, key, mac, owner)
	before := ledger.SortedPayload{UtteranceID: "claude-prompt:1", GoalID: old.ID, Confidence: 0.95}
	if filed, err := mac.store.RecordSort(key, before, time.Now()); filed || err != ledger.ErrLogMoved {
		t.Fatalf("an answer asked for before the repair: filed %t, %v", filed, err)
	}
}

func rewindOwner(t *testing.T, owner syncHost, head int64, keys ...string) {
	t.Helper()
	for _, query := range []string{`DELETE FROM ledger_events WHERE seq>?1`, `UPDATE sqlite_sequence SET seq=?1 WHERE name='ledger_events'`} {
		if _, err := owner.db.Exec(query, head); err != nil {
			t.Fatal(err)
		}
	}
	owner.store.Forget(keys...)
}
