package daemon

import (
	"strings"
	"testing"

	"github.com/zm2231/agenthail/internal/github"
)

func TestAWatchedPullRequestWakesForARequiredFailureAfterASameNameOptionalOne(t *testing.T) {
	w := newWatchRig(t)
	test := github.Check{Name: "test", Required: true, State: github.CheckPassed}
	optional := github.Check{Name: "build", State: github.CheckFailed}
	required := github.Check{Name: "build", Required: true, State: github.CheckPending}
	w.fake.setStatus(openStatus(w.ref, "aaaaaaa1111", test, optional, required))
	w.tick()
	w.tick()
	wakes := wakesFor(t, w.d.Registry, "to")
	if len(wakes) != 1 || !strings.Contains(wakes[0], "an optional check failed: build.") {
		t.Fatalf("after the optional failure: %q", wakes)
	}
	required.State = github.CheckFailed
	w.fake.setStatus(openStatus(w.ref, "aaaaaaa1111", test, optional, required))
	w.tick()
	w.tick()
	wakes = wakesFor(t, w.d.Registry, "to")
	if len(wakes) != 2 || !strings.Contains(wakes[1], "checks failed: build.") {
		t.Fatalf("after the required failure: %q", wakes)
	}
	if row := w.row(); row.Checks != "failing" || strings.Join(row.FailedChecks, ", ") != "optional: build, build" {
		t.Fatalf("stored row: checks=%q failed=%q", row.Checks, row.FailedChecks)
	}
}
