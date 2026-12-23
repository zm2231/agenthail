package ledger_test

import (
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/ledger"
)

func TestTheRunningDigestEqualsTheFullOneAsTheLogChanges(t *testing.T) {
	mac, owner := newSyncHost(t), newSyncHost(t)
	searchAsk(t, mac.store)
	adopt(t, project, mac, owner)
	now := time.Now()
	agrees := func(what string, store *ledger.Store) ledger.LogDigest {
		t.Helper()
		through, err := store.DigestThrough(project)
		if err != nil {
			t.Fatal(err)
		}
		running, differed, err := store.RunningLogDigest(project, through, now)
		if err != nil || differed {
			t.Fatalf("%s: differed=%v err=%v", what, differed, err)
		}
		if full := digestOf(t, store, through); running != full || running.Count == 0 {
			t.Fatalf("%s: running %+v, full %+v", what, running, full)
		}
		return running
	}
	both := func(what string) {
		t.Helper()
		if replica, authoritative := agrees(what+", on the replica", mac.store), agrees(what+", on the owner", owner.store); replica != authoritative {
			t.Fatalf("%s: replica %+v, owner %+v", what, replica, authoritative)
		}
	}

	both("at the first check")
	items(t, owner.store, "add the index")
	syncOnce(t, project, mac, owner)
	both("after an event from the owner")
	capture(t, mac.store, project, "claude-prompt:later", "said on the replica")
	items(t, owner.store, "said while it waits")
	agrees("with an event waiting for its owner position", mac.store)
	syncOnce(t, project, mac, owner)
	both("after the replayed event got its owner position")

	var last int64
	if err := mac.db.QueryRow(`SELECT MAX(owner_seq) FROM ledger_events WHERE project_key=?`, project).Scan(&last); err != nil {
		t.Fatal(err)
	}
	if _, err := mac.db.Exec(`UPDATE ledger_events SET owner_seq=0 WHERE project_key=? AND owner_seq=?`, project, last-1); err != nil {
		t.Fatal(err)
	}
	agrees("with a position missing below the last", mac.store)
	if _, err := mac.db.Exec(`UPDATE ledger_events SET owner_seq=? WHERE project_key=? AND owner_seq=0`, last-1, project); err != nil {
		t.Fatal(err)
	}
	both("after an event got a position the digest had passed")

	agrees("after a restart", ledger.NewStore(mac.db, mac.db))
}

func TestARunningDigestThatWentWrongIsReplacedWithinAnHour(t *testing.T) {
	host := newSyncHost(t)
	capture(t, host.store, project, "claude-prompt:first", "said first")
	through, err := host.store.DigestThrough(project)
	if err != nil {
		t.Fatal(err)
	}
	now := time.Now()
	running := func(at time.Time) (ledger.LogDigest, bool) {
		t.Helper()
		digest, differed, err := host.store.RunningLogDigest(project, through, at)
		if err != nil {
			t.Fatal(err)
		}
		return digest, differed
	}
	before, _ := running(now)
	if _, err := host.db.Exec(`UPDATE ledger_events SET payload=CAST(payload AS TEXT)||' ' WHERE project_key=? AND seq=?`, project, through); err != nil {
		t.Fatal(err)
	}
	if kept, differed := running(now.Add(59 * time.Minute)); kept != before || differed {
		t.Fatalf("within the hour the log was hashed again: differed=%v", differed)
	}
	if replaced, differed := running(now.Add(time.Hour)); !differed || replaced != digestOf(t, host.store, through) {
		t.Fatalf("after an hour differed=%v; want the full digest and the difference reported", differed)
	}
	if _, differed := running(now.Add(time.Hour + time.Minute)); differed {
		t.Fatal("the difference was reported again after the full digest replaced it")
	}
}

func TestALedgerMovedAwayLeavesNoRunningDigestForTheNextOneUnderItsKey(t *testing.T) {
	host := newSyncHost(t)
	capture(t, host.store, project, "claude-prompt:first", "said first")
	through, err := host.store.DigestThrough(project)
	if err != nil {
		t.Fatal(err)
	}
	if _, _, err := host.store.RunningLogDigest(project, through, time.Now()); err != nil {
		t.Fatal(err)
	}
	if _, err := host.db.Exec(`UPDATE ledger_events SET payload=CAST(payload AS TEXT)||' ' WHERE project_key=? AND seq=?`, project, through); err != nil {
		t.Fatal(err)
	}
	host.store.Forget(project)
	if digest, differed, err := host.store.RunningLogDigest(project, through, time.Now()); err != nil || differed || digest != digestOf(t, host.store, through) {
		t.Fatalf("digest %+v differed=%v err=%v; want the full one", digest, differed, err)
	}
}

// A repair can fill the positions it emptied again, so their count and sum stay what they were.
func TestARepairStartsTheRunningDigestOver(t *testing.T) {
	digest := func(t *testing.T, host syncHost, key string) {
		t.Helper()
		_, cursor, err := host.store.Owner(key)
		if err != nil {
			t.Fatal(err)
		}
		running, differed, err := host.store.RunningLogDigest(key, cursor, time.Now())
		if err != nil || differed {
			t.Fatalf("differed=%v err=%v", differed, err)
		}
		if full, err := host.store.LogDigest(key, cursor); err != nil || running != full {
			t.Fatalf("running %+v, full %+v (%v)", running, full, err)
		}
	}
	t.Run("the owner went back", func(t *testing.T) {
		const key = "repo:github.com/example/widget"
		mac, owner := newSyncHost(t), newSyncHost(t)
		at := time.Now().Add(-time.Hour)
		addItems(t, owner, key, at, "one", "two", "three")
		adopt(t, key, mac, owner)
		backup, err := owner.store.LatestSeq(key)
		if err != nil {
			t.Fatal(err)
		}
		addItems(t, owner, key, at, "lost")
		syncOnce(t, key, mac, owner)
		digest(t, mac, key)
		rewindOwner(t, owner, backup, key)
		addItems(t, owner, key, at.Add(time.Minute), "new")
		theirs, err := owner.store.ExportEvents(key, backup, 100)
		if err != nil {
			t.Fatal(err)
		}
		found, err := mac.store.Diverge(key, backup+1, theirs)
		if err != nil {
			t.Fatal(err)
		}
		if err := mac.store.TakeOwnerLog(key, owner.id, found.Repair()); err != nil {
			t.Fatal(err)
		}
		pullAll(t, key, mac, owner)
		sameLedger(t, key, mac, owner)
		digest(t, mac, key)
	})
	t.Run("this host went back", func(t *testing.T) {
		r := restoreFollower(t)
		r.recordOverTheLostNumbers(t)
		syncOnce(t, restoredKey, r.mac, r.owner)
		digest(t, r.mac, restoredKey)
		if err := r.mac.store.SendHiddenAgain(restoredKey, r.owner.id, r.hidden(t)); err != nil {
			t.Fatal(err)
		}
		pullAll(t, restoredKey, r.mac, r.owner)
		digest(t, r.mac, restoredKey)
	})
}
