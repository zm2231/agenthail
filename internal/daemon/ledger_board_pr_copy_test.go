package daemon

import (
	"errors"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/daemon/prwatch"
	"github.com/zm2231/agenthail/internal/github"
	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/registry"
)

func TestASessionsOwnPROpenedLineDoesNotReopenAPullRequestTheWatcherSawMerge(t *testing.T) {
	url := "https://github.com/acme/app/pull/42"
	merged := time.Now().Add(-time.Hour)
	item := ledger.WorkItem{State: ledger.WorkInReview, Timeline: []ledger.WorkEntry{
		{Kind: "log", Text: ledger.PRLine(ledger.PRMerged, url), At: merged, Source: ledger.WorkSourcePRItem},
		{Kind: "log", Text: ledger.PRLine(ledger.PROpened, url), At: merged.Add(time.Minute)},
	}}
	read := registry.SessionPR{URL: url, Number: 42, State: "open", Checks: "failing", ReadChangedAt: merged.Add(-time.Hour)}
	prs := itemPRs(item, map[string]registry.SessionPR{url: read})
	if len(prs) != 1 || prs[0].State != "merged" {
		t.Fatalf("a session's own opened line after the watcher's merged line shows %+v", prs)
	}
	if lane := boardLane(item, &ledgerPageFlight{PRs: prs}); lane == laneCIFailing {
		t.Fatalf("a merged pull request sits in %q", lane)
	}
}

func TestALogLineOnlyASessionWroteTiesNoPullRequestToTheItem(t *testing.T) {
	url := "https://github.com/acme/app/pull/42"
	item := ledger.WorkItem{Timeline: []ledger.WorkEntry{{Kind: "log", Text: ledger.PRLine(ledger.PROpened, url), At: time.Now()}}}
	if prs := itemPRs(item, map[string]registry.SessionPR{url: {URL: url, Number: 42, State: "open"}}); len(prs) != 0 {
		t.Fatalf("a session's own PR line tied %+v to the item", prs)
	}
}

func TestTheBoardPrefersAWatchedCopyThenTheOneAReadChangedLast(t *testing.T) {
	d, _, _, _, _ := daemonFixture(t)
	now := time.Now()
	watched := registry.SessionPR{SessionID: "a", Watch: true, Checks: "failing", ReadChangedAt: now.Add(-time.Hour), LastReadAt: now}
	unwatched := registry.SessionPR{SessionID: "b", Checks: "passing", ReadChangedAt: now, LastReadAt: now}
	if !d.fresherPR(watched, unwatched) || d.fresherPR(unwatched, watched) {
		t.Fatal("a copy that stopped being read beat one the watcher still reads")
	}
	changedLater := registry.SessionPR{SessionID: "c", Watch: true, Checks: "passing", ReadChangedAt: now.Add(-time.Minute), LastReadAt: now.Add(-time.Minute)}
	if !d.fresherPR(changedLater, watched) || d.fresherPR(watched, changedLater) {
		t.Fatal("between watched copies, the one whose read moved LastReadAt last won over the one a read changed last")
	}
	never := registry.SessionPR{SessionID: "d", Watch: true}
	if d.fresherPR(never, unwatched) {
		t.Fatal("a watched copy never read beat a read one")
	}
	rewatched := registry.SessionPR{SessionID: "e", Watch: true, Checks: "failing"}
	if d.fresherPR(rewatched, unwatched) || !d.fresherPR(unwatched, rewatched) {
		t.Fatal("a copy whose watch turned back on beat a read copy before its own read")
	}
	tiedA, tiedB := registry.SessionPR{SessionID: "a", Watch: true, Checks: "failing", ReadChangedAt: now}, registry.SessionPR{SessionID: "b", Watch: true, Checks: "passing", ReadChangedAt: now}
	if !d.fresherPR(tiedA, tiedB) || d.fresherPR(tiedB, tiedA) {
		t.Fatal("tied copies are not ordered by session, as the desktop orders them")
	}
}

func TestTheBoardSwitchesCopiesOfAPullRequestOnlyWithAReadThatRepublishes(t *testing.T) {
	w := newWatchRig(t)
	other := linkWatched(t, w.d.Registry, "from", 42)
	failing := github.Check{Name: "test", Required: true, State: github.CheckFailed}
	passing := github.Check{Name: "test", Required: true, State: github.CheckPassed}
	statuses := []github.Status{
		openStatus(w.ref, "aaaaaaa1111", failing),
		openStatus(w.ref, "aaaaaaa1111", failing),
		openStatus(w.ref, "aaaaaaa1111", passing),
		openStatus(w.ref, "aaaaaaa1111", passing),
		openStatus(w.ref, "aaaaaaa1111", failing),
		openStatus(w.ref, "bbbbbbb2222", failing),
		openStatus(w.ref, "bbbbbbb2222", failing),
	}
	shown := func() registry.SessionPR { return w.d.linkedPRs()[other.URL()] }
	drain := func() bool {
		select {
		case <-w.d.catalogNudge:
			return true
		default:
			return false
		}
	}
	for step, status := range statuses {
		if step == 3 {
			if _, err := w.d.Registry.SetPRWatch("from", acmeApp.String(), 42, false); err != nil {
				t.Fatal(err)
			}
		}
		before := shown()
		drain()
		w.fake.setStatus(status)
		w.tick()
		after, republished := shown(), drain()
		switched := before.SessionID != after.SessionID || before.Checks != after.Checks || before.HeadSHA != after.HeadSHA || !before.ReadChangedAt.Equal(after.ReadChangedAt)
		if switched && !republished {
			t.Fatalf("step %d: the board's copy went from %+v to %+v with no republish", step, before, after)
		}
		if step >= 3 && after.SessionID != "to" {
			t.Fatalf("step %d: the board shows the unwatched copy %+v over the watched one", step, after)
		}
	}
}

func TestAFirstReadThatMatchesTheLinkStillRepublishes(t *testing.T) {
	w := newWatchRig(t)
	status := openStatus(w.ref, "aaaaaaa1111")
	status.Mergeable, status.Review = "", ""
	w.fake.setStatus(status)
	w.tick()
	if _, err := w.d.Registry.LinkPR(registry.SessionPR{SessionID: "from", Repo: acmeApp.String(), Number: 42, URL: w.ref.URL(), Source: registry.PRSourceAgent, Title: status.Title, State: status.State, HeadSHA: status.HeadSHA}, true, time.Now()); err != nil {
		t.Fatal(err)
	}
	select {
	case <-w.d.catalogNudge:
	default:
	}
	w.tick()
	pr, _, err := w.d.Registry.SessionPR("from", acmeApp.String(), 42)
	if err != nil || pr.ReadChangedAt.IsZero() {
		t.Fatalf("first read not recorded: %+v %v", pr, err)
	}
	select {
	case <-w.d.catalogNudge:
	default:
		t.Fatal("a first read that set when the copy last changed did not republish, so a board can switch to it unheard")
	}
}

func TestACopyWhoseWatchTurnsBackOnWaitsForARealReadBeforeTheBoardShowsIt(t *testing.T) {
	w := newWatchRig(t)
	linkWatched(t, w.d.Registry, "from", 42)
	url := w.ref.URL()
	setWatch := func(session string, on bool) {
		t.Helper()
		if _, err := w.d.Registry.SetPRWatch(session, acmeApp.String(), 42, on); err != nil {
			t.Fatal(err)
		}
	}
	w.fake.setStatus(openStatus(w.ref, "aaaaaaa1111", github.Check{Name: "test", Required: true, State: github.CheckFailed}))
	w.tick()
	setWatch("to", false)
	w.fake.setStatus(openStatus(w.ref, "aaaaaaa1111", github.Check{Name: "test", Required: true, State: github.CheckPassed}))
	w.tick()
	setWatch("from", false)
	if older, _, _ := w.d.Registry.SessionPR("to", acmeApp.String(), 42); older.Checks != "failing" {
		t.Fatalf("setup: the older copy reads %q", older.Checks)
	}
	w.fake.mu.Lock()
	w.fake.watchErr = errors.New("GitHub did not answer")
	w.fake.mu.Unlock()
	setWatch("to", true)
	w.now = w.now.Add(prwatch.SweepEvery)
	if err := w.d.prs.Watch(t.Context(), w.now); err == nil {
		t.Fatal("setup: the read did not fail")
	}
	if shown := w.d.linkedPRs()[url]; shown.Checks != "passing" {
		t.Fatalf("a copy whose watch just turned on, unread since, beat the copy read last: %+v", shown)
	}
	w.fake.mu.Lock()
	w.fake.watchErr = nil
	w.fake.mu.Unlock()
	select {
	case <-w.d.catalogNudge:
	default:
	}
	w.tick()
	if shown := w.d.linkedPRs()[url]; shown.SessionID != "to" || shown.Checks != "passing" {
		t.Fatalf("once read, the watched copy should show what GitHub has: %+v", shown)
	}
	select {
	case <-w.d.catalogNudge:
	default:
		t.Fatal("the read that made the watched copy the one shown did not republish")
	}
}

func TestAnEndedPullRequestWhoseWatchTurnsBackOnStaysEndedOnTheBoard(t *testing.T) {
	for _, ended := range []string{"merged", "closed"} {
		t.Run(ended, func(t *testing.T) {
			w := newWatchRig(t)
			w.unwatched()
			url := w.ref.URL()
			item := ledger.WorkItem{State: ledger.WorkInReview, Timeline: []ledger.WorkEntry{{Kind: "log", Text: ledger.PRLine(ledger.PROpened, url), At: time.Now(), Source: ledger.WorkSourcePRItem}}}
			status := openStatus(w.ref, "aaaaaaa1111")
			status.State = ended
			w.fake.setStatus(status)
			w.seenWithin(5, func(r registry.SessionPR) bool { return r.State == ended })
			if _, err := w.d.Registry.SetPRWatch("to", acmeApp.String(), 42, true); err != nil {
				t.Fatal(err)
			}
			if prs := itemPRs(item, w.d.linkedPRs()); len(prs) != 1 || prs[0].State != ended {
				t.Fatalf("turning the watch back on before any read made a %s pull request read %+v", ended, prs)
			}
		})
	}
}
