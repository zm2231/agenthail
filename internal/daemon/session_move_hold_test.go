package daemon

import (
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
)

func TestARestartedSessionStaysHeldUntilAPassListsIt(t *testing.T) {
	var holds moveHolds
	holds.hold("restarted", surface.KindClaude)
	restarted := time.Now()
	holds.restartedAt("restarted", restarted)
	holds.end("restarted")
	listed := map[string]struct{}{"restarted": {}}

	holds.passed(surface.KindClaude, restarted.Add(-time.Second), listed)
	holds.passed(surface.KindCodex, restarted.Add(time.Second), listed)
	if !holds.has("restarted") {
		t.Fatal("a pass that began before the restart, or of another surface, ended the hold")
	}
	holds.passed(surface.KindClaude, restarted.Add(time.Second), nil)
	if !holds.has("restarted") {
		t.Fatal("a pass that missed the restarted session ended its hold")
	}
	holds.passed(surface.KindClaude, restarted.Add(2*time.Second), listed)
	if holds.has("restarted") {
		t.Fatal("a pass that listed the restarted session kept it held")
	}

	holds.hold("gone", surface.KindClaude)
	holds.restartedAt("gone", restarted)
	holds.end("gone")
	for pass := range catalogOmissionThreshold {
		if !holds.has("gone") {
			t.Fatalf("the hold ended after %d passes missed the session", pass)
		}
		holds.passed(surface.KindClaude, restarted.Add(time.Second), nil)
	}
	if holds.has("gone") {
		t.Fatal("a session no pass lists stayed held past the omission threshold")
	}
}
