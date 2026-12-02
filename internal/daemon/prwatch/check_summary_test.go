package prwatch

import (
	"testing"

	"github.com/zm2231/agenthail/internal/github"
)

func TestTheChecksSummaryTellsARequiredFailureFromAnOptionalOne(t *testing.T) {
	check := func(name string, required bool, state string) github.Check {
		return github.Check{Name: name, Required: required, State: state}
	}
	for want, checks := range map[string][]github.Check{
		"":                    nil,
		"failing":             {check("test", true, github.CheckFailed), check("native", false, github.CheckPassed)},
		ChecksOptionalFailing: {check("test", true, github.CheckPassed), check("native", false, github.CheckFailed)},
		"pending":             {check("test", true, github.CheckPending), check("native", false, github.CheckFailed)},
		"passing":             {check("test", true, github.CheckPassed), check("native", false, github.CheckPassed)},
	} {
		if got := checkSummary(checks); got != want {
			t.Fatalf("%+v reads %q, want %q", checks, got, want)
		}
	}
	if got := checkSummary([]github.Check{check("test", false, github.CheckPassed), check("native", false, github.CheckFailed)}); got != "failing" {
		t.Fatalf("with no check marked required, any failure fails: %q", got)
	}
}
