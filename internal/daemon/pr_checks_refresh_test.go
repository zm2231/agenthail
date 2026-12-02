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
	required.State = github.CheckPassed
	fake.setStatus(openStatus(ref, "aaaaaaa1111", required, optional))
	if err := d.prs.RefreshFailingChecks(t.Context()); err != nil {
		t.Fatal(err)
	}
	row, _, err := r.SessionPR("to", acmeApp.String(), 42)
	if err != nil || row.Checks != prwatch.ChecksOptionalFailing || row.Watch {
		t.Fatalf("the unwatched row reads %+v %v", row, err)
	}
	if got := len(wakesFor(t, r, "to")); got != woke {
		t.Fatalf("rereading the summary woke the session: %d wakes, had %d", got, woke)
	}
	if err := d.prs.RefreshFailingChecks(t.Context()); err != nil || len(fake.watchReads) != 2 {
		t.Fatalf("a summary that no longer reads failing was read again: %d reads, %v", len(fake.watchReads), err)
	}
}
