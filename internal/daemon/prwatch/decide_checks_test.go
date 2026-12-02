package prwatch

import (
	"strings"
	"testing"

	"github.com/zm2231/agenthail/internal/github"
	"github.com/zm2231/agenthail/internal/registry"
)

func TestAWakeSaysWhichFailedCheckMatters(t *testing.T) {
	check := func(name string, required bool, state string) github.Check {
		return github.Check{Name: name, Required: required, State: state}
	}
	for name, tc := range map[string]struct {
		checks []github.Check
		want   string
	}{
		"only an optional check failed": {
			[]github.Check{check("test", true, github.CheckPassed), check("native", false, github.CheckFailed)},
			"all required checks passed; an optional check failed: native",
		},
		"two optional checks failed": {
			[]github.Check{check("test", true, github.CheckPassed), check("native", false, github.CheckFailed), check("ipad", false, github.CheckFailed)},
			"all required checks passed; optional checks failed: native, ipad",
		},
		"a required and an optional check failed": {
			[]github.Check{check("test", true, github.CheckFailed), check("native", false, github.CheckFailed)},
			"checks failed: test; an optional check failed: native",
		},
		"no check is marked required": {
			[]github.Check{check("test", false, github.CheckPassed), check("native", false, github.CheckFailed)},
			"checks failed: native",
		},
	} {
		verdict := decidePR(registry.SessionPR{Watch: true}, github.Status{State: "open", HeadSHA: "aaaaaaa", Checks: tc.checks}, "")
		if got := strings.Join(verdict.reasons, "; "); got != tc.want {
			t.Fatalf("%s: the wake says %q, want %q", name, got, tc.want)
		}
	}
	seen := registry.SessionPR{Watch: true, HeadSHA: "aaaaaaa", FailedChecks: []string{"native"}, PassedHead: "aaaaaaa"}
	again := decidePR(seen, github.Status{State: "open", HeadSHA: "aaaaaaa", Checks: []github.Check{check("test", true, github.CheckPassed), check("native", false, github.CheckFailed)}}, "")
	if len(again.reasons) != 0 {
		t.Fatalf("a failure already told wakes again: %q", again.reasons)
	}
}
