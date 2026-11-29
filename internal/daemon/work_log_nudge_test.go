package daemon

import (
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/surface"
)

func TestAWorkingHolderThatHasNotLoggedForAnHourIsNudgedOnce(t *testing.T) {
	d, r, _ := ledgerDaemon(t)
	p := addLedgerProject(t, r, "proj-nudge", "nudge-key")
	start := time.Now().Add(-2 * time.Hour)
	worker := p.session(t, r, "worker")
	idle := p.session(t, r, "idle")
	worker.Status = surface.StatusBusy
	if err := r.RecordObservedSession(worker); err != nil {
		t.Fatal(err)
	}
	for _, holder := range []string{worker.ID, idle.ID, "fresh"} {
		added, err := p.store.Work(ledger.WorkRequest{ProjectKey: p.key, SessionID: holder, Action: ledger.WorkAdd, Text: "work of " + holder}, start)
		if err != nil {
			t.Fatal(err)
		}
		at := start
		if holder == "fresh" {
			at = time.Now()
		}
		if _, err := p.store.Work(ledger.WorkRequest{ProjectKey: p.key, SessionID: holder, Action: ledger.WorkClaim, ItemID: added.Item.ID}, at); err != nil {
			t.Fatal(err)
		}
	}
	now := time.Now()
	d.nudgeQuietHolders(now)
	d.nudgeQuietHolders(now.Add(2 * workLogNudgePass))
	queued, err := r.ActiveQueue(worker.ID, d.adapters())
	if err != nil {
		t.Fatal(err)
	}
	if len(queued) != 1 || !strings.Contains(queued[0].Message, "have not logged to it") || !strings.Contains(queued[0].Message, "nudge-key-W1") {
		t.Fatalf("the busy, quiet holder got %+v, want one nudge for nudge-key-W1", queued)
	}
	if count := r.QueueCount(idle.ID); count != 0 {
		t.Fatalf("an idle holder was sent %d nudges", count)
	}
}
