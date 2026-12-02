package daemon

import (
	"fmt"
	"slices"
	"sync/atomic"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/daemon/prwatch"
	"github.com/zm2231/agenthail/internal/github"
	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/registry"
)

func (w *watchRig) row() registry.SessionPR {
	w.t.Helper()
	pr, found, err := w.d.Registry.SessionPR("to", acmeApp.String(), 42)
	if err != nil || !found {
		w.t.Fatalf("pull request row: found=%t err=%v", found, err)
	}
	return pr
}

func (w *watchRig) reads() int {
	w.fake.mu.Lock()
	defer w.fake.mu.Unlock()
	count := 0
	for _, refs := range w.fake.watchReads {
		if slices.Contains(refs, w.ref) {
			count++
		}
	}
	return count
}

func (w *watchRig) unwatched() {
	w.t.Helper()
	w.fake.setStatus(openStatus(w.ref, "aaaaaaa1111", github.Check{Name: "test", Required: true, State: github.CheckFailed}))
	w.tick()
	w.personSets("unwatch")
	if w.watching() {
		w.t.Fatal("unwatch left the watch on")
	}
}

func (w *watchRig) seenWithin(sweeps int, want func(registry.SessionPR) bool) registry.SessionPR {
	w.t.Helper()
	for range sweeps {
		w.tick()
		if row := w.row(); want(row) {
			return row
		}
	}
	w.t.Fatalf("not seen within %d sweeps: %+v", sweeps, w.row())
	return registry.SessionPR{}
}

func TestAnUnwatchedPullRequestShowsWhatGitHubHasWithinTenMinutesWithoutWakingAnyone(t *testing.T) {
	w := newWatchRig(t)
	w.unwatched()
	woke, reads := len(wakesFor(t, w.d.Registry, "to")), w.reads()
	status := openStatus(w.ref, "bbbbbbb2222", github.Check{Name: "test", Required: true, State: github.CheckPassed}, github.Check{Name: "native", State: github.CheckFailed})
	status.Title, status.Review = "ci: nightly iPad tests", "approved"
	w.fake.setStatus(status)
	row := w.seenWithin(5, func(r registry.SessionPR) bool { return r.HeadSHA == "bbbbbbb2222" })
	if row.Title != "ci: nightly iPad tests" || row.Review != "approved" || row.Checks != prwatch.ChecksOptionalFailing || row.Watch || len(row.FailedChecks) != 0 {
		t.Fatalf("the unwatched row reads %+v", row)
	}
	if got := w.reads() - reads; got != 1 {
		t.Fatalf("five sweeps read the unwatched pull request %d times, want once", got)
	}
	status.State = "merged"
	w.fake.setStatus(status)
	if row := w.seenWithin(5, func(r registry.SessionPR) bool { return r.State == "merged" }); row.Watch {
		t.Fatalf("the merged row turned its watch on: %+v", row)
	}
	reads = w.reads()
	for range 10 {
		w.tick()
	}
	if got := w.reads() - reads; got != 0 {
		t.Fatalf("a merged unwatched pull request was read %d more times", got)
	}
	if got := len(wakesFor(t, w.d.Registry, "to")); got != woke {
		t.Fatalf("rereading an unwatched pull request woke its session: %d wakes, had %d", got, woke)
	}
}

func TestAPullRequestWhoseWatchTheCommentLimitStoppedStillShowsItsMerge(t *testing.T) {
	w := newWatchRig(t)
	status := openStatus(w.ref, "aaaaaaa1111")
	w.fake.setStatus(status)
	w.tick()
	for i := 1; i <= prwatch.CommentWakeLimit; i++ {
		at := w.now.Add(prwatch.SweepEvery)
		status.Remarks = append(status.Remarks, github.Remark{ID: fmt.Sprint("c", i), Kind: github.RemarkComment, Author: "pat", At: at})
		w.fake.setStatus(status)
		w.tick()
	}
	if w.watching() {
		t.Fatalf("the watch did not stop after %d comment-only wakes", prwatch.CommentWakeLimit)
	}
	woke := len(wakesFor(t, w.d.Registry, "to"))
	status.State = "merged"
	w.fake.setStatus(status)
	w.seenWithin(5, func(r registry.SessionPR) bool { return r.State == "merged" })
	if got := len(wakesFor(t, w.d.Registry, "to")); got != woke {
		t.Fatalf("the merge of a pull request no one watches woke its session: %d wakes, had %d", got, woke)
	}
}

func TestAnUnwatchedPullRequestKeepsItsRowWhenGitHubCannotBeRead(t *testing.T) {
	w := newWatchRig(t)
	w.unwatched()
	before := w.row()
	status := openStatus(w.ref, "bbbbbbb2222")
	status.State = "merged"
	w.fake.setStatus(status)
	w.fake.watchErr = &github.UnavailableError{Reason: "gh is not signed in to github.com; run gh auth login"}
	for range 5 {
		_ = w.d.prs.Watch(t.Context(), w.now)
		w.now = w.now.Add(prwatch.SweepEvery)
	}
	if after := w.row(); after.State != before.State || after.HeadSHA != before.HeadSHA || after.Checks != before.Checks {
		t.Fatalf("a failed read changed the row: before %+v after %+v", before, after)
	}
}

func TestAnUnwatchedPullRequestIsNotReadWhileTheHostIsUnderTheRateFloor(t *testing.T) {
	w := newWatchRig(t)
	w.unwatched()
	w.fake.rateRemaining = 50
	reads := w.reads()
	for w.reads() == reads {
		w.tick()
	}
	w.fake.rateRemaining = 0
	before, reads := w.row(), w.reads()
	status := openStatus(w.ref, "bbbbbbb2222")
	status.State = "merged"
	w.fake.setStatus(status)
	for range 10 {
		w.tick()
	}
	if after := w.row(); w.reads() != reads || after.State != before.State || after.HeadSHA != before.HeadSHA {
		t.Fatalf("a host under the rate floor was read (%d reads, had %d) or the row changed: %+v", w.reads(), reads, after)
	}
}

func TestAReadWhoseRowChangesMidReadWritesNothing(t *testing.T) {
	w := newWatchRig(t)
	w.unwatched()
	before := w.row()
	w.fake.setStatus(openStatus(w.ref, "bbbbbbb2222"))
	fired := false
	w.fake.duringRead = func() {
		w.fake.duringRead, fired = nil, true
		if _, err := w.d.Registry.SetPRItem("to", acmeApp.String(), 42, "ledger", "W1"); err != nil {
			t.Error(err)
		}
	}
	for range 5 {
		if w.tick(); fired {
			break
		}
	}
	if after := w.row(); !fired || after.HeadSHA != before.HeadSHA {
		t.Fatalf("a read whose row changed mid-read wrote it (read made: %t): %+v", fired, after)
	}
}

func TestAnUnchangedReadOfAnUnwatchedPullRequestStillCountsAsItsLatestReadAndRereadsOpenBoards(t *testing.T) {
	w := newWatchRig(t)
	w.unwatched()
	before := w.row()
	var version atomic.Value
	version.Store("before")
	page := make(chan string, 1)
	boards := &w.d.ledgerBoards
	boards.mu.Lock()
	boards.read = func(string) string { return version.Load().(string) }
	boards.pages, boards.shown = map[string]map[uint64]chan string{"proj": {1: page}}, map[string]string{"proj": "before"}
	boards.mu.Unlock()
	version.Store("after")
	w.seenWithin(5, func(r registry.SessionPR) bool { return !r.LastReadAt.Equal(before.LastReadAt) })
	if after := w.row(); !after.ReadChangedAt.Equal(before.ReadChangedAt) || after.Checks != before.Checks {
		t.Fatalf("a read that changed nothing moved what the row shows: before %+v after %+v", before, after)
	}
	select {
	case got := <-page:
		if got != "after" {
			t.Fatalf("the open work page was sent %q", got)
		}
	default:
		t.Fatal("a read that may change which copy the work board shows did not reread the open board")
	}
}

func TestAMergeSeenOnlyByTheRegistryTakesTheWorkOutOfTheCIFailingLane(t *testing.T) {
	url := "https://github.com/acme/app/pull/42"
	opened := time.Now().Add(-time.Hour)
	item := ledger.WorkItem{State: ledger.WorkInReview, Timeline: []ledger.WorkEntry{{Kind: "log", Text: ledger.PRLine(ledger.PROpened, url), At: opened}}}
	read := registry.SessionPR{URL: url, Number: 42, State: "merged", Checks: "failing", LastReadAt: time.Now(), ReadChangedAt: time.Now()}
	prs := itemPRs(item, map[string]registry.SessionPR{url: read})
	if len(prs) != 1 || prs[0].State != "merged" {
		t.Fatalf("the board reads %+v for a pull request GitHub says merged", prs)
	}
	if lane := boardLane(item, &ledgerPageFlight{PRs: prs}); lane == laneCIFailing {
		t.Fatalf("a merged pull request kept its work in %q", lane)
	}
	read.State = "open"
	if prs := itemPRs(item, map[string]registry.SessionPR{url: read}); prs[0].State != "open" || boardLane(item, &ledgerPageFlight{PRs: prs}) != laneCIFailing {
		t.Fatalf("an open failing pull request left the CI failing lane: %+v", prs)
	}
}

func TestAPullRequestReopenedAfterAnOlderClosedReadStaysOpenOnTheBoard(t *testing.T) {
	url := "https://github.com/acme/app/pull/42"
	closedRead := time.Now().Add(-time.Hour)
	item := ledger.WorkItem{State: ledger.WorkInReview, Timeline: []ledger.WorkEntry{{Kind: "log", Text: ledger.PRLine(ledger.PROpened, url), At: time.Now()}}}
	read := registry.SessionPR{URL: url, Number: 42, State: "closed", Checks: "failing", LastReadAt: closedRead, ReadChangedAt: closedRead}
	if prs := itemPRs(item, map[string]registry.SessionPR{url: read}); prs[0].State != "open" {
		t.Fatalf("a read older than the item's opened line overrode it: %+v", prs)
	}
}

func TestAMergeReadIsStampedWhenItLandsSoALineLoggedDuringTheReadDoesNotOutrankIt(t *testing.T) {
	w := newWatchRig(t)
	w.unwatched()
	status := openStatus(w.ref, "aaaaaaa1111")
	status.State = "merged"
	w.fake.setStatus(status)
	var inFlight time.Time
	w.fake.duringRead = func() {
		w.fake.duringRead, inFlight = nil, time.Now()
	}
	row := w.seenWithin(5, func(r registry.SessionPR) bool { return r.State == "merged" })
	if row.ReadChangedAt.Before(inFlight.Truncate(time.Millisecond)) || row.ReadChangedAt.After(time.Now()) {
		t.Fatalf("the merge was stamped %s, not when it landed (read in flight at %s)", row.ReadChangedAt, inFlight)
	}
}

func TestAMergeReadInTheSameSecondAsTheOpenedLineWins(t *testing.T) {
	url := "https://github.com/acme/app/pull/42"
	second := time.Now().Truncate(time.Second)
	item := ledger.WorkItem{State: ledger.WorkInReview, Timeline: []ledger.WorkEntry{{Kind: "log", Text: ledger.PRLine(ledger.PROpened, url), At: second}}}
	read := registry.SessionPR{URL: url, Number: 42, State: "merged", Checks: "failing", LastReadAt: second.Add(900 * time.Millisecond), ReadChangedAt: second.Add(900 * time.Millisecond)}
	if prs := itemPRs(item, map[string]registry.SessionPR{url: read}); prs[0].State != "merged" {
		t.Fatalf("a merge read in the opened line's second lost to it, and the row is never reread once merged: %+v", prs)
	}
}

func TestAnOlderBoardReadNeverLandsAfterANewerOne(t *testing.T) {
	d, _, _, _, _ := daemonFixture(t)
	boards := &d.ledgerBoards
	page := make(chan string, 1)
	paused, release := make(chan struct{}), make(chan struct{})
	var version atomic.Value
	version.Store("old")
	var calls atomic.Int32
	boards.mu.Lock()
	boards.read = func(string) string {
		seen := version.Load().(string)
		if calls.Add(1) == 1 {
			close(paused)
			<-release
		}
		return seen
	}
	boards.pages, boards.shown = map[string]map[uint64]chan string{"proj": {1: page}}, map[string]string{"proj": ""}
	boards.mu.Unlock()
	older := make(chan struct{})
	go func() { defer close(older); d.readLedgerBoards(t.Context()) }()
	<-paused
	version.Store("new")
	newer := make(chan struct{})
	go func() { defer close(newer); d.readLedgerBoards(t.Context()) }()
	select {
	case <-newer:
	case <-time.After(200 * time.Millisecond):
	}
	close(release)
	<-older
	<-newer
	boards.mu.Lock()
	shown := boards.shown["proj"]
	boards.mu.Unlock()
	if got := <-page; got != "new" || shown != "new" {
		t.Fatalf("the page holds %q and the watcher recorded %q after an older read finished around a newer one", got, shown)
	}
}
