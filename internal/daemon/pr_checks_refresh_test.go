package daemon

import (
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/daemon/prwatch"
	"github.com/zm2231/agenthail/internal/github"
)

func staleFailingPR(t *testing.T) (*Daemon, *fakeGitHub, github.Ref, func() string) {
	t.Helper()
	d, r, _, _, _ := daemonFixture(t)
	ref := linkWatched(t, r, "to", 42)
	fake := &fakeGitHub{viewer: "agent"}
	d.github = fake
	fake.setStatus(openStatus(ref, "aaaaaaa1111", github.Check{Name: "test", Required: true, State: github.CheckFailed}, github.Check{Name: "native", State: github.CheckFailed}))
	if err := d.prs.Watch(t.Context(), time.Now()); err != nil {
		t.Fatal(err)
	}
	if _, err := r.SetPRWatch("to", acmeApp.String(), 42, false); err != nil {
		t.Fatal(err)
	}
	checks := func() string {
		row, _, err := r.SessionPR("to", acmeApp.String(), 42)
		if err != nil {
			t.Fatal(err)
		}
		return row.Checks
	}
	return d, fake, ref, checks
}

func optionalOnly(ref github.Ref, head string) github.Status {
	return openStatus(ref, head, github.Check{Name: "test", Required: true, State: github.CheckPassed}, github.Check{Name: "native", State: github.CheckFailed})
}

func TestAStaleFailingSummaryIsRereadOnceWithoutWakingAnyone(t *testing.T) {
	d, fake, ref, _ := staleFailingPR(t)
	r := d.Registry
	before, _, _ := r.SessionPR("to", acmeApp.String(), 42)
	woke := len(wakesFor(t, r, "to"))
	stale := before
	stale.Wakes--
	if changed, err := r.SetPRStatus(stale, "open", prwatch.ChecksOptionalFailing); err != nil || changed {
		t.Fatalf("a summary computed from an older read overwrote a newer one: %v %v", changed, err)
	}
	fake.setStatus(optionalOnly(ref, "aaaaaaa1111"))
	if err := d.prs.RefreshFailingChecks(t.Context()); err != nil {
		t.Fatal(err)
	}
	row, _, _ := r.SessionPR("to", acmeApp.String(), 42)
	if row.Checks != prwatch.ChecksOptionalFailing || row.Watch || !row.ReadChangedAt.Equal(before.ReadChangedAt) {
		t.Fatalf("the unwatched row reads %+v", row)
	}
	if got := len(wakesFor(t, r, "to")); got != woke {
		t.Fatalf("rereading the summary woke the session: %d wakes, had %d", got, woke)
	}
	reads := len(fake.watchReads)
	if err := d.prs.RefreshFailingChecks(t.Context()); err != nil || len(fake.watchReads) != reads || d.prs.RefreshPending() {
		t.Fatalf("a reread that landed was made again: %d reads, had %d, %v", len(fake.watchReads), reads, err)
	}
}

func TestAnUnwatchedPullRequestWithANewCommitStillHasItsSummaryReread(t *testing.T) {
	d, fake, ref, checks := staleFailingPR(t)
	fake.setStatus(optionalOnly(ref, "bbbbbbb2222"))
	if err := d.prs.RefreshFailingChecks(t.Context()); err != nil {
		t.Fatal(err)
	}
	if got := checks(); got != prwatch.ChecksOptionalFailing {
		t.Fatalf("an unwatched PR's new head left its summary at %q; no sweep reads it", got)
	}
}

func TestAStartupRereadThatFailsIsRetriedUntilItLands(t *testing.T) {
	d, fake, ref, checks := staleFailingPR(t)
	fake.setStatus(optionalOnly(ref, "aaaaaaa1111"))
	fake.watchErr = &github.UnavailableError{Reason: "gh is not signed in to github.com; run gh auth login"}
	if err := d.prs.RefreshFailingChecks(t.Context()); err == nil || !d.prs.RefreshPending() || checks() != "failing" {
		t.Fatal("a reread GitHub never answered was dropped")
	}
	fake.watchErr = nil
	if err := d.prs.RefreshFailingChecks(t.Context()); err != nil {
		t.Fatal(err)
	}
	if got := checks(); got != prwatch.ChecksOptionalFailing || d.prs.RefreshPending() {
		t.Fatalf("the retried reread left the summary at %q", got)
	}
}

func TestAStartupRereadWaitsOutARateLimitAndStaysPending(t *testing.T) {
	d, fake, ref, checks := staleFailingPR(t)
	fake.setStatus(optionalOnly(ref, "aaaaaaa1111"))
	fake.watchErr = &github.RateLimitedError{Message: "API rate limit exceeded"}
	if err := d.prs.RefreshFailingChecks(t.Context()); err == nil {
		t.Fatal("a rate-limited reread reported success")
	}
	reads := len(fake.watchReads)
	fake.watchErr = nil
	if err := d.prs.Watch(t.Context(), time.Now()); err != nil {
		t.Fatal(err)
	}
	if err := d.prs.RefreshFailingChecks(t.Context()); err != nil || len(fake.watchReads) != reads {
		t.Fatalf("a host backing off after the reread's rate limit was read again: %d reads, had %d, %v", len(fake.watchReads), reads, err)
	}
	if !d.prs.RefreshPending() || checks() != "failing" {
		t.Fatal("a reread that never landed was dropped")
	}
}

func TestARereadWhoseWriteLosesARaceIsMadeAgain(t *testing.T) {
	d, fake, ref, checks := staleFailingPR(t)
	fake.setStatus(optionalOnly(ref, "aaaaaaa1111"))
	fake.duringRead = func() {
		fake.duringRead = nil
		if _, err := d.Registry.SetPRItem("to", acmeApp.String(), 42, "ledger", "W1"); err != nil {
			t.Error(err)
		}
	}
	if err := d.prs.RefreshFailingChecks(t.Context()); err != nil {
		t.Fatal(err)
	}
	if checks() != "failing" || !d.prs.RefreshPending() {
		t.Fatal("a write refused because the row changed mid-read left nothing pending")
	}
	if err := d.prs.RefreshFailingChecks(t.Context()); err != nil {
		t.Fatal(err)
	}
	if got := checks(); got != prwatch.ChecksOptionalFailing || d.prs.RefreshPending() {
		t.Fatalf("the second reread left the summary at %q", got)
	}
}

func TestUnwatchingDuringARereadOfANewCommitStillLands(t *testing.T) {
	d, fake, ref, checks := staleFailingPR(t)
	if _, err := d.Registry.SetPRWatch("to", acmeApp.String(), 42, true); err != nil {
		t.Fatal(err)
	}
	fake.setStatus(optionalOnly(ref, "bbbbbbb2222"))
	fake.duringRead = func() {
		fake.duringRead = nil
		if _, err := d.Registry.SetPRWatch("to", acmeApp.String(), 42, false); err != nil {
			t.Error(err)
		}
	}
	woke := len(wakesFor(t, d.Registry, "to"))
	if err := d.prs.RefreshFailingChecks(t.Context()); err != nil {
		t.Fatal(err)
	}
	if !d.prs.RefreshPending() {
		t.Fatal("a watched row skipped for its new commit left nothing pending")
	}
	if err := d.prs.RefreshFailingChecks(t.Context()); err != nil {
		t.Fatal(err)
	}
	if got := checks(); got != prwatch.ChecksOptionalFailing || d.prs.RefreshPending() {
		t.Fatalf("a PR unwatched mid-read kept the summary %q", got)
	}
	if got := len(wakesFor(t, d.Registry, "to")); got != woke {
		t.Fatalf("the reread woke the session: %d wakes, had %d", got, woke)
	}
}

func TestAnUnwatchedPullRequestMergedOrClosedSinceStopsReadingOpenAndFailing(t *testing.T) {
	for _, state := range []string{"merged", "closed"} {
		t.Run(state, func(t *testing.T) {
			d, fake, ref, checks := staleFailingPR(t)
			status := optionalOnly(ref, "aaaaaaa1111")
			status.State = state
			fake.setStatus(status)
			woke := len(wakesFor(t, d.Registry, "to"))
			if err := d.prs.RefreshFailingChecks(t.Context()); err != nil {
				t.Fatal(err)
			}
			row, _, _ := d.Registry.SessionPR("to", acmeApp.String(), 42)
			if row.State != state || checks() != prwatch.ChecksOptionalFailing || d.prs.RefreshPending() {
				t.Fatalf("a PR %s on GitHub still reads %s and %s", state, row.State, row.Checks)
			}
			if got := len(wakesFor(t, d.Registry, "to")); got != woke {
				t.Fatalf("the reread woke the session: %d wakes, had %d", got, woke)
			}
		})
	}
}

func TestAWatchedPullRequestMergedSinceIsLeftToTheSweep(t *testing.T) {
	d, fake, ref, checks := staleFailingPR(t)
	if _, err := d.Registry.SetPRWatch("to", acmeApp.String(), 42, true); err != nil {
		t.Fatal(err)
	}
	status := optionalOnly(ref, "aaaaaaa1111")
	status.State = "merged"
	fake.setStatus(status)
	if err := d.prs.RefreshFailingChecks(t.Context()); err != nil {
		t.Fatal(err)
	}
	row, _, _ := d.Registry.SessionPR("to", acmeApp.String(), 42)
	if row.State != "open" || checks() != "failing" || !d.prs.RefreshPending() {
		t.Fatalf("the reread settled a watched PR's merge itself: %s %s", row.State, row.Checks)
	}
}
