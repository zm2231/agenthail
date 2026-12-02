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

func TestARequiredFailureWakesAfterAnOptionalOneOfTheSameName(t *testing.T) {
	check := func(required bool, state string) github.Check {
		return github.Check{Name: "build", Required: required, State: state}
	}
	test := github.Check{Name: "test", Required: true, State: github.CheckPassed}
	status := func(checks ...github.Check) github.Status {
		return github.Status{State: "open", HeadSHA: "aaaaaaa", Checks: append([]github.Check{test}, checks...)}
	}
	row := registry.SessionPR{Watch: true, HeadSHA: "aaaaaaa"}
	optional := decidePR(row, status(check(false, github.CheckFailed), check(true, github.CheckPending)), "")
	if got := strings.Join(optional.reasons, "; "); got != "an optional check failed: build" {
		t.Fatalf("the optional failure wakes with %q", got)
	}
	again := decidePR(optional.row, status(check(false, github.CheckFailed), check(true, github.CheckPending)), "")
	if len(again.reasons) != 0 {
		t.Fatalf("the same optional failure wakes again: %q", again.reasons)
	}
	required := decidePR(again.row, status(check(false, github.CheckFailed), check(true, github.CheckFailed)), "")
	if got := strings.Join(required.reasons, "; "); got != "checks failed: build" {
		t.Fatalf("the required failure after the optional one wakes with %q", got)
	}
	if got := strings.Join(required.row.FailedChecks, ", "); got != "optional: build, build" {
		t.Fatalf("failed checks are stored as %q", got)
	}
	repeat := decidePR(required.row, status(check(false, github.CheckFailed), check(true, github.CheckFailed)), "")
	if len(repeat.reasons) != 0 {
		t.Fatalf("the same required failure wakes again: %q", repeat.reasons)
	}
	legacy := decidePR(registry.SessionPR{Watch: true, HeadSHA: "aaaaaaa", FailedChecks: []string{"build"}, PassedHead: "aaaaaaa"}, status(check(false, github.CheckFailed)), "")
	if len(legacy.reasons) != 0 {
		t.Fatalf("an optional failure stored before by bare name wakes again: %q", legacy.reasons)
	}
}

func TestStoredFailuresOfDifferentChecksNeverCollide(t *testing.T) {
	test := github.Check{Name: "test", Required: true, State: github.CheckPassed}
	for _, tc := range []struct{ first, second github.Check }{
		{github.Check{Name: "build", State: github.CheckFailed}, github.Check{Name: "optional: build", Required: true, State: github.CheckFailed}},
		{github.Check{Name: "optional: build", Required: true, State: github.CheckFailed}, github.Check{Name: "build", State: github.CheckFailed}},
		{github.Check{Name: "optional: build", State: github.CheckFailed}, github.Check{Name: "required: optional: build", Required: true, State: github.CheckFailed}},
		{github.Check{Name: "build", Required: true, State: github.CheckFailed}, github.Check{Name: "required: build", Required: true, State: github.CheckFailed}},
		{github.Check{Name: "build", State: github.CheckFailed}, github.Check{Name: "optional: build", State: github.CheckFailed}},
		{github.Check{Name: "optional: build", State: github.CheckFailed}, github.Check{Name: "build", State: github.CheckFailed}},
	} {
		row := registry.SessionPR{Watch: true, HeadSHA: "aaaaaaa", PassedHead: "aaaaaaa"}
		one := decidePR(row, github.Status{State: "open", HeadSHA: "aaaaaaa", Checks: []github.Check{test, tc.first}}, "")
		two := decidePR(one.row, github.Status{State: "open", HeadSHA: "aaaaaaa", Checks: []github.Check{test, tc.first, tc.second}}, "")
		if len(one.reasons) != 1 || len(two.reasons) != 1 || !strings.HasSuffix(two.reasons[0], ": "+tc.second.Name) {
			t.Fatalf("%q then %q: first %q, second %q, stored %q", tc.first.Name, tc.second.Name, one.reasons, two.reasons, two.row.FailedChecks)
		}
	}
}
