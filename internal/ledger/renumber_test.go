package ledger_test

import (
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/ledger"
)

const (
	restoredKey = "repo:github.com/example/widget"
	otherKey    = "repo:github.com/example/other"
)

type restoredHost struct{ mac, owner syncHost }

// restoreFollower leaves the paired host as a backup taken before it recorded and shared three messages.
func restoreFollower(t *testing.T) restoredHost {
	t.Helper()
	mac, owner := newSyncHost(t), newSyncHost(t)
	at := time.Now().Add(-time.Hour)
	addItems(t, owner, restoredKey, at, "one", "two")
	if _, _, err := owner.store.EnsureGoal(restoredKey, "infrastructure", "agent"); err != nil {
		t.Fatal(err)
	}
	adopt(t, restoredKey, mac, owner)
	backup, err := mac.store.LatestSeq(restoredKey)
	if err != nil {
		t.Fatal(err)
	}
	_, cursor, err := mac.store.Owner(restoredKey)
	if err != nil {
		t.Fatal(err)
	}
	for _, ref := range []string{"other 1", "other 2", "other 3", "other 4"} {
		record(t, mac, otherKey, ledger.EventUtterance, ref, at)
	}
	for _, ref := range []string{"old 1", "old 2", "old 3"} {
		record(t, mac, restoredKey, ledger.EventUtterance, ref, at)
	}
	syncOnce(t, restoredKey, mac, owner)
	rewindOwner(t, mac, backup, restoredKey, otherKey)
	if _, err := mac.db.Exec(`UPDATE ledger_state SET owner_cursor=? WHERE project_key=?`, cursor, restoredKey); err != nil {
		t.Fatal(err)
	}
	return restoredHost{mac, owner}
}

func record(t *testing.T, host syncHost, key string, typ ledger.EventType, ref string, at time.Time) {
	t.Helper()
	payload := `{"utteranceId":"` + ref + `","text":"` + ref + `"}`
	if typ == ledger.EventSorted {
		payload = `{"utteranceId":"` + strings.TrimPrefix(ref, "sorted:") + `","goalId":"widget-G1","confidence":0.95}`
	}
	if _, err := host.store.AppendEvent(ledger.Event{ProjectKey: key, Type: typ, Ref: ref, Payload: []byte(payload), CreatedAt: at}); err != nil {
		t.Fatalf("record %s: %v", ref, err)
	}
}

func (r restoredHost) refs(t *testing.T) string {
	t.Helper()
	events, err := r.owner.store.ExportEvents(restoredKey, 0, 500)
	if err != nil {
		t.Fatal(err)
	}
	var refs []string
	for _, e := range events {
		if e.Ref != "" {
			refs = append(refs, e.Ref)
		}
	}
	return strings.Join(refs, ", ")
}

// recordOverTheLostNumbers records events that take the numbers of the lost ones.
func (r restoredHost) recordOverTheLostNumbers(t *testing.T) {
	t.Helper()
	for _, ref := range []string{"filler 1", "filler 2", "filler 3", "filler 4"} {
		record(t, r.mac, otherKey, ledger.EventUtterance, ref, time.Now())
	}
	record(t, r.mac, restoredKey, ledger.EventUtterance, "new 1", time.Now())
	record(t, r.mac, restoredKey, ledger.EventSorted, "sorted:new 1", time.Now())
	record(t, r.mac, restoredKey, ledger.EventUtterance, "new 2", time.Now())
	record(t, r.mac, restoredKey, ledger.EventUtterance, "new 3", time.Now())
}

const everything = "old 1, old 2, old 3, new 1, sorted:new 1, new 2, new 3"

func TestWordsRecordedAfterARestoreAreKeptBesideTheOnesTheRestoreTookAway(t *testing.T) {
	r := restoreFollower(t)
	r.recordOverTheLostNumbers(t)
	pullAll(t, restoredKey, r.mac, r.owner)
	syncOnce(t, restoredKey, r.mac, r.owner)
	sameLedger(t, restoredKey, r.mac, r.owner)
	if got := r.refs(t); got != everything {
		t.Fatalf("the owner holds %s, want %s", got, everything)
	}
}

func TestEveryMessageIsRecordedAfterARestoreOnAHostWithTwoProjects(t *testing.T) {
	r := restoreFollower(t)
	pullAll(t, restoredKey, r.mac, r.owner)
	for _, ref := range []string{"a", "b", "c", "d", "e", "f", "g", "h"} {
		record(t, r.mac, restoredKey, ledger.EventUtterance, ref, time.Now())
	}
	syncOnce(t, restoredKey, r.mac, r.owner)
	sameLedger(t, restoredKey, r.mac, r.owner)
}

func TestAMessageCapturedAgainAfterARestoreIsTheOwnersCopy(t *testing.T) {
	r := restoreFollower(t)
	for _, ref := range []string{"old 3", "old 1", "old 2"} {
		record(t, r.mac, restoredKey, ledger.EventUtterance, ref, time.Now())
	}
	pullAll(t, restoredKey, r.mac, r.owner)
	syncOnce(t, restoredKey, r.mac, r.owner)
	sameLedger(t, restoredKey, r.mac, r.owner)
	if got := r.refs(t); got != "old 1, old 2, old 3" {
		t.Fatalf("the owner holds %s", got)
	}
}

func (r restoredHost) hidden(t *testing.T) ledger.Hidden {
	t.Helper()
	theirs, err := r.owner.store.ExportEvents(restoredKey, 0, 500)
	if err != nil {
		t.Fatal(err)
	}
	first := int64(0)
	for _, e := range theirs {
		if e.Ref == "old 1" {
			first = e.Seq
		}
	}
	for len(theirs) > 0 && theirs[0].Seq < first {
		theirs = theirs[1:]
	}
	found, err := r.mac.store.Diverge(restoredKey, first, theirs)
	if err != nil {
		t.Fatal(err)
	}
	return found.Hidden
}

func TestWordsAnOwnerDroppedAreSentAgainWhereverTheRepairIsCutShort(t *testing.T) {
	cuts := map[string]func(t *testing.T, r restoredHost){
		"never": func(*testing.T, restoredHost) {},
		"after the owner recorded them": func(t *testing.T, r restoredHost) {
			pullAll(t, restoredKey, r.mac, r.owner)
			pending, err := r.mac.store.PendingReplay(restoredKey, 500)
			if err != nil || len(pending) == 0 {
				t.Fatalf("pending %d, %v", len(pending), err)
			}
			if _, err := r.owner.store.AcceptEvents(restoredKey, r.mac.id, pending); err != nil {
				t.Fatal(err)
			}
		},
		"after one page": func(t *testing.T, r restoredHost) {
			_, cursor, err := r.mac.store.Owner(restoredKey)
			if err != nil {
				t.Fatal(err)
			}
			page, err := r.owner.store.ExportEvents(restoredKey, cursor, 1)
			if err != nil {
				t.Fatal(err)
			}
			if err := r.mac.store.ApplyPulled(restoredKey, r.owner.id, page); err != nil {
				t.Fatal(err)
			}
			record(t, r.mac, restoredKey, ledger.EventUtterance, "between", time.Now())
		},
	}
	for name, cut := range cuts {
		t.Run(name, func(t *testing.T) {
			r := restoreFollower(t)
			r.recordOverTheLostNumbers(t)
			syncOnce(t, restoredKey, r.mac, r.owner)
			if got := r.refs(t); strings.Contains(got, "new 1,") {
				t.Fatalf("the owner did not drop the words, so there is nothing to repair: %s", got)
			}
			hidden := r.hidden(t)
			if hidden.Messages() != 2 || len(hidden.Events) != 3 {
				t.Fatalf("%d messages in %d dropped events, want 2 in 3", hidden.Messages(), len(hidden.Events))
			}
			if err := r.mac.store.SendHiddenAgain(restoredKey, r.owner.id, hidden); err != nil {
				t.Fatal(err)
			}
			cut(t, r)
			r.mac.store.Forget(restoredKey)
			pullAll(t, restoredKey, r.mac, r.owner)
			syncOnce(t, restoredKey, r.mac, r.owner)
			sameLedger(t, restoredKey, r.mac, r.owner)
			got := strings.TrimSuffix(r.refs(t), ", between")
			if want := "old 1, old 2, old 3, new 3, new 1, sorted:new 1, new 2"; got != want {
				t.Fatalf("the owner holds %s, want %s", got, want)
			}
		})
	}
}

func TestARepairOfDroppedWordsPlannedFromAnOlderLogChangesNothing(t *testing.T) {
	r := restoreFollower(t)
	r.recordOverTheLostNumbers(t)
	syncOnce(t, restoredKey, r.mac, r.owner)
	hidden := r.hidden(t)
	addItems(t, r.owner, restoredKey, time.Now(), "three")
	pullAll(t, restoredKey, r.mac, r.owner)
	before := replicaLog(t, r.mac.db, restoredKey)
	if err := r.mac.store.SendHiddenAgain(restoredKey, r.owner.id, hidden); err != ledger.ErrLogMoved {
		t.Fatalf("a repair planned before the log grew answered %v", err)
	}
	if after := replicaLog(t, r.mac.db, restoredKey); after != before {
		t.Fatalf("the log changed\nbefore:\n%s\nafter:\n%s", before, after)
	}
}
