package daemon

import (
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/daemon/prwatch"
	"github.com/zm2231/agenthail/internal/github"
)

func TestAStaleFailingSummaryIsRereadOnceWithoutWakingAnyone(t *testing.T) {
	d, r, _, _, _ := daemonFixture(t)
	ref := linkWatched(t, r, "to", 42)
	fake := &fakeGitHub{viewer: "agent"}
	d.github = fake
	required := github.Check{Name: "test", Required: true, State: github.CheckFailed}
	optional := github.Check{Name: "native", State: github.CheckFailed}
	fake.setStatus(openStatus(ref, "aaaaaaa1111", required, optional))
	if err := d.prs.Watch(t.Context(), time.Now()); err != nil {
		t.Fatal(err)
	}
	if _, err := r.SetPRWatch("to", acmeApp.String(), 42, false); err != nil {
		t.Fatal(err)
	}
	woke := len(wakesFor(t, r, "to"))
	before, _, err := r.SessionPR("to", acmeApp.String(), 42)
	if err != nil {
		t.Fatal(err)
	}
	stale := before
	stale.Wakes--
	if changed, err := r.SetPRChecks(stale, prwatch.ChecksOptionalFailing); err != nil || changed {
		t.Fatalf("a summary computed from an older read overwrote a newer one: %v %v", changed, err)
	}
	fake.setStatus(openStatus(ref, "bbbbbbb2222", github.Check{Name: "test", Required: true, State: github.CheckPassed}, optional))
	if err := d.prs.RefreshFailingChecks(t.Context()); err != nil {
		t.Fatal(err)
	}
	if row, _, _ := r.SessionPR("to", acmeApp.String(), 42); row.Checks != "failing" {
		t.Fatalf("a new head's checks were written without the sweep's read: %q", row.Checks)
	}
	required.State = github.CheckPassed
	fake.setStatus(openStatus(ref, "aaaaaaa1111", required, optional))
	if err := d.prs.RefreshFailingChecks(t.Context()); err != nil {
		t.Fatal(err)
	}
	row, _, err := r.SessionPR("to", acmeApp.String(), 42)
	if err != nil || row.Checks != prwatch.ChecksOptionalFailing || row.Watch {
		t.Fatalf("the unwatched row reads %+v %v", row, err)
	}
	if !row.ReadChangedAt.Equal(before.ReadChangedAt) {
		t.Fatalf("a checks-only reread made the row look freshly read: %v -> %v", before.ReadChangedAt, row.ReadChangedAt)
	}
	if got := len(wakesFor(t, r, "to")); got != woke {
		t.Fatalf("rereading the summary woke the session: %d wakes, had %d", got, woke)
	}
	if err := d.prs.RefreshFailingChecks(t.Context()); err != nil || len(fake.watchReads) != 3 {
		t.Fatalf("a summary that no longer reads failing was read again: %d reads, %v", len(fake.watchReads), err)
	}
}

func TestTheStartupRereadHonoursAndRecordsAHostsBackoff(t *testing.T) {
	d, r, _, _, _ := daemonFixture(t)
	ref := linkWatched(t, r, "to", 42)
	fake := &fakeGitHub{viewer: "agent"}
	d.github = fake
	fake.setStatus(openStatus(ref, "aaaaaaa1111", github.Check{Name: "test", Required: true, State: github.CheckFailed}))
	if err := d.prs.Watch(t.Context(), time.Now()); err != nil {
		t.Fatal(err)
	}
	fake.watchErr = &github.RateLimitedError{Message: "API rate limit exceeded"}
	if err := d.prs.RefreshFailingChecks(t.Context()); err == nil {
		t.Fatal("a rate-limited reread reported success")
	}
	reads := len(fake.watchReads)
	fake.watchErr = nil
	_ = d.prs.Watch(t.Context(), time.Now())
	if err := d.prs.RefreshFailingChecks(t.Context()); err != nil || len(fake.watchReads) != reads {
		t.Fatalf("a host backing off after the reread's rate limit was read again: %d reads, had %d, %v", len(fake.watchReads), reads, err)
	}
}
