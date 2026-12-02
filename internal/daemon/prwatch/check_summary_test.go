package prwatch

import (
	"testing"

	"github.com/zm2231/agenthail/internal/github"
)

func TestTheChecksSummaryTellsARequiredFailureFromAnOptionalOne(t *testing.T) {
	check := func(name string, required bool, state string) github.Check {
		return github.Check{Name: name, Required: required, State: state}
	}
	for _, tc := range []struct {
		want   string
		checks []github.Check
	}{
		{"", nil},
		{"failing", []github.Check{check("test", true, github.CheckFailed), check("native", false, github.CheckPassed)}},
		{"failing", []github.Check{check("test", true, github.CheckFailed), check("lint", true, github.CheckPending)}},
		{ChecksOptionalFailing, []github.Check{check("test", true, github.CheckPassed), check("native", false, github.CheckFailed)}},
		{"pending", []github.Check{check("test", true, github.CheckPending), check("native", false, github.CheckFailed)}},
		{"pending", []github.Check{check("test", true, github.CheckPassed), check("native", false, github.CheckPending)}},
		{"passing", []github.Check{check("test", true, github.CheckPassed), check("native", false, github.CheckPassed)}},
		{"failing", []github.Check{check("test", false, github.CheckPassed), check("native", false, github.CheckFailed)}},
	} {
		if got := checkSummary(tc.checks); got != tc.want {
			t.Fatalf("%+v reads %q, want %q", tc.checks, got, tc.want)
		}
	}
}
