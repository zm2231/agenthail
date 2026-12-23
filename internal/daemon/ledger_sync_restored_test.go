package daemon

import (
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/testkit"
)

// restoreFollower leaves the paired host as a backup taken before it shared two messages.
func (s sharedLedger) restoreFollower(t *testing.T) (lost []string) {
	t.Helper()
	store := s.mac.daemon.ledgerStore()
	backup, err := store.LatestSeq(widgetKey)
	if err != nil {
		t.Fatal(err)
	}
	_, cursor, err := store.Owner(widgetKey)
	if err != nil {
		t.Fatal(err)
	}
	lost = append(lost, capturePrompt(t, s.mac, "local-a", "p-lost-1", "first words after the backup"), capturePrompt(t, s.mac, "local-a", "p-lost-2", "second words after the backup"))
	s.sync(t)
	time.Sleep(1100 * time.Millisecond)
	s.host.ledgerMu.Lock()
	defer s.host.ledgerMu.Unlock()
	for query, value := range map[string]int64{
		`DELETE FROM ledger_events WHERE seq>?1`:                                  backup,
		`UPDATE sqlite_sequence SET seq=?1 WHERE name='ledger_events'`:            backup,
		`UPDATE ledger_state SET owner_cursor=?1 WHERE owner_host_id NOT IN ('')`: cursor,
	} {
		if _, err := s.mac.reg.WriteDB().Exec(query, value); err != nil {
			t.Fatal(err)
		}
	}
	store.Forget(widgetKey)
	s.host.ledgerPulled = nil
	return lost
}

// loseWords records messages on a restored host and sends them as one that does not pull first: the owner drops them.
// before runs before this host can sync again.
func (s sharedLedger) loseWords(t *testing.T, before func(), prompts ...string) (refs []string) {
	t.Helper()
	// Recording wakes the sync loop, which would pull first.
	s.host.ledgerMu.Lock()
	defer s.host.ledgerMu.Unlock()
	for _, prompt := range prompts {
		refs = append(refs, capturePrompt(t, s.mac, "local-a", prompt, "words the owner drops: "+prompt))
	}
	store := s.mac.daemon.ledgerStore()
	pending, err := store.PendingReplay(widgetKey, -1)
	if err != nil {
		t.Fatal(err)
	}
	seqs, err := s.owner.daemon.ledgerStore().AcceptEvents(widgetKey, s.mac.daemon.hostIdentity().ID, pending)
	if err != nil {
		t.Fatal(err)
	}
	if err := store.MarkReplayed(widgetKey, pending, seqs); err != nil {
		t.Fatal(err)
	}
	for _, ref := range refs {
		if n := countEvents(t, s.owner.reg, ledger.EventUtterance, ref); n != 0 {
			t.Fatal("the owner recorded the words, so there is nothing to repair")
		}
	}
	if before != nil {
		before()
	}
	return refs
}

func (s sharedLedger) positionOf(t *testing.T, ref string) int64 {
	t.Helper()
	var seq int64
	if err := s.owner.reg.ReadDB().QueryRow(`SELECT seq FROM ledger_events WHERE project_key=? AND ref=?`, widgetKey, ref).Scan(&seq); err != nil {
		t.Fatal(err)
	}
	return seq
}

func (s sharedLedger) ownerHas(t *testing.T, refs ...string) {
	t.Helper()
	for _, ref := range refs {
		if n := countEvents(t, s.owner.reg, ledger.EventUtterance, ref); n != 1 {
			t.Fatalf("the owner holds %s %d times", ref, n)
		}
	}
}

func TestARestoredHostSendsItsNewWordsOnlyOnceItKnowsTheOwnersLog(t *testing.T) {
	s := shareLedger(t)
	lost := s.restoreFollower(t)
	s.owner.gate.pullsRefused.Store(true)
	words := capturePrompt(t, s.mac, "local-a", "p-new", "words before the first sync")
	s.sync(t)
	if n := countEvents(t, s.owner.reg, ledger.EventUtterance, words); n != 0 {
		t.Fatal("words were sent before this host saw the owner's log")
	}
	if view := syncViewOf(t, s.mac); view.Unreplayed != 1 {
		t.Fatalf("the unsent words are marked as sent: %+v", view)
	}
	s.owner.gate.pullsRefused.Store(false)
	s.sync(t)
	sameLedgerOnBothHosts(t, widgetKey, s.mac, s.owner)
	s.ownerHas(t, append(lost, words)...)
	if told := s.leadTold(t); len(told) != 0 {
		t.Fatalf("nothing went wrong, but the lead was told %q", told)
	}

	s.owner.gate.pullsRefused.Store(true)
	later := capturePrompt(t, s.mac, "local-a", "p-later", "words while the owner's pages fail")
	s.sync(t)
	s.ownerHas(t, later)
}

func TestWordsTheOwnerDroppedAreSentAgainAndTheLeadIsToldOnce(t *testing.T) {
	s := shareLedger(t)
	lost := s.restoreFollower(t)
	words := s.loseWords(t, nil, "p-new")[0]
	s.sync(t)
	sameLedgerOnBothHosts(t, widgetKey, s.mac, s.owner)
	s.ownerHas(t, append(lost, words)...)
	if view := syncViewOf(t, s.mac); view.Log != "match" || view.Held != "" || len(view.SetAside) != 0 {
		t.Fatalf("sync status: %+v", view)
	}
	s.forgetState(t)
	testkit.Eventually(t, "the restarted daemon to sync", 20*time.Second, func() bool { s.sync(t); return syncViewOf(t, s.mac).Log == "match" })
	if told := s.leadTold(t); len(told) != 1 || !strings.Contains(told[0], "messages from the person: 1.") {
		t.Fatalf("the lead was told %q", told)
	}
}

func TestDroppedWordsAreHeldWhenReusedNumbersDoNotExplainEveryDifference(t *testing.T) {
	cases := map[string]func(t *testing.T, s sharedLedger, lost []string){
		"another event has other content": func(t *testing.T, s sharedLedger, lost []string) {
			if _, err := s.mac.reg.WriteDB().Exec(`UPDATE ledger_events SET payload=CAST(payload AS TEXT)||' ' WHERE project_key=? AND ref=?`, widgetKey, "claude-prompt:p-before"); err != nil {
				t.Fatal(err)
			}
		},
		"the owner was restored too": func(t *testing.T, s sharedLedger, lost []string) {
			s.restoreOwner(t, s.positionOf(t, lost[0]))
			s.add(t, s.owner, "remote-a", "made after the owner's restore")
		},
		"the owner was restored too and has nothing new": func(t *testing.T, s sharedLedger, lost []string) {
			s.restoreOwner(t, s.positionOf(t, lost[0]))
		},
		"the owner was restored too and a clock was ahead": func(t *testing.T, s sharedLedger, lost []string) {
			ahead := time.Now().Add(time.Hour).UTC().Format("2006-01-02T15:04:05Z")
			if _, err := s.owner.reg.WriteDB().Exec(`UPDATE ledger_events SET created_at=? WHERE project_key=? AND ref=?`, ahead, widgetKey, lost[0]); err != nil {
				t.Fatal(err)
			}
			s.restoreOwner(t, s.positionOf(t, lost[0]))
		},
		"this host lacks an event it already pulled past": func(t *testing.T, s sharedLedger, lost []string) {
			for _, query := range []string{
				`UPDATE ledger_state SET owner_cursor=(SELECT MAX(owner_seq) FROM ledger_events WHERE project_key=?1) WHERE project_key=?1`,
				`DELETE FROM ledger_events WHERE project_key=?1 AND ref='claude-prompt:p-before'`,
			} {
				if _, err := s.mac.reg.WriteDB().Exec(query, widgetKey); err != nil {
					t.Fatal(err)
				}
			}
			s.mac.daemon.ledgerStore().Forget(widgetKey)
		},
	}
	for name, also := range cases {
		t.Run(name, func(t *testing.T) {
			s := shareLedger(t)
			lost := s.restoreFollower(t)
			var before string
			s.loseWords(t, func() {
				also(t, s, lost)
				before, _ = eventLog(t, widgetKey, s.mac.reg, "owner_seq")
			}, "p-new-1", "p-new-2")
			s.sync(t)
			if view := syncViewOf(t, s.mac); view.Held == "" {
				t.Fatalf("sync status: %+v", view)
			}
			after, _ := eventLog(t, widgetKey, s.mac.reg, "owner_seq")
			for line := range strings.Lines(before) {
				if !strings.Contains(after, strings.TrimSpace(line)) {
					t.Fatalf("this host changed %s\nafter:\n%s", line, after)
				}
			}
			if files := ledgerFiles(t, s.mac); len(files) != 0 {
				t.Fatalf("events were set aside: %v", files)
			}
		})
	}
}

func TestAPlanToSetEventsAsideIsNotReportedOnceTheirWordsWereSentAgain(t *testing.T) {
	s := shareLedger(t)
	s.restoreFollower(t)
	words := s.loseWords(t, func() {
		found, err := s.mac.daemon.ledgerDivergence(t.Context(), s.host, widgetKey, 1)
		if err != nil {
			t.Fatal(err)
		}
		if repair := found.Repair(); len(repair.SetAside) != 1 {
			t.Fatalf("the plan sets %d events aside, want the dropped words", len(repair.SetAside))
		} else if _, err := s.mac.daemon.writeLedgerSetAside(widgetKey, s.host, repair); err != nil {
			t.Fatal(err)
		}
	}, "p-new")[0]
	s.sync(t)
	s.ownerHas(t, words)
	if view := syncViewOf(t, s.mac); len(view.SetAside) != 0 {
		t.Fatalf("events still in the log are reported as set aside: %+v", view.SetAside)
	}
}
