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
		"an optional and a required check share a name": {
			[]github.Check{check("test", true, github.CheckPassed), check("build", false, github.CheckFailed), check("build", true, github.CheckFailed)},
			"checks failed: build",
		},
		"a required and an optional check share a name, required first": {
			[]github.Check{check("test", true, github.CheckPassed), check("build", true, github.CheckFailed), check("build", false, github.CheckFailed)},
			"checks failed: build",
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
	moved := decidePR(registry.SessionPR{Watch: true, HeadSHA: "aaaaaaa", FailedChecks: []string{"native"}, PassedHead: "aaaaaaa"}, github.Status{State: "open", HeadSHA: "bbbbbbb", Checks: []github.Check{check("test", true, github.CheckPassed), check("native", false, github.CheckFailed)}}, "")
	if got := strings.Join(moved.reasons, "; "); got != "all required checks passed; an optional check failed: native" {
		t.Fatalf("a new head wakes with %q", got)
	}
	first, _, _ := strings.Cut(prWakeMessage("@crew", moved.row, moved.reasons), "\n")
	if first != "[agenthail] @crew's pull request #0 (): all required checks passed; an optional check failed: native." {
		t.Fatalf("the first line reads %q", first)
	}
}

func TestAPassIsNotToldAgainWhenOnlyTheMergeStateMoves(t *testing.T) {
	build := github.Check{Name: "build", Required: true, State: github.CheckPassed}
	waiting := github.Check{Name: github.UnlistedRequired, Required: true, State: github.CheckPending}
	row, told := registry.SessionPR{Watch: true}, 0
	for _, checks := range [][]github.Check{{build, waiting}, {build}, {build, waiting}, {build}} {
		verdict := decidePR(row, github.Status{State: "open", HeadSHA: "aaaaaaa", Checks: checks}, "")
		row, told = verdict.row, told+len(verdict.reasons)
	}
	if told != 1 {
		t.Fatalf("the pass was told %d times", told)
	}
}
