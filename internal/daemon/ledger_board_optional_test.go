package daemon

import (
	"testing"

	"github.com/zm2231/agenthail/internal/daemon/prwatch"
	"github.com/zm2231/agenthail/internal/ledger"
)

func TestAnOptionalCheckFailingKeepsWorkOutOfTheCIFailingLane(t *testing.T) {
	item := ledger.WorkItem{State: ledger.WorkInReview}
	optional := &ledgerPageFlight{PRs: []ledgerPagePR{{State: "open", Checks: prwatch.ChecksOptionalFailing}}}
	if lane := boardLane(item, optional); lane != laneReview {
		t.Fatalf("an optional check failing put the work in %q", lane)
	}
	if lane := boardLane(item, &ledgerPageFlight{PRs: []ledgerPagePR{{State: "open", Checks: "failing"}}}); lane != laneCIFailing {
		t.Fatalf("a required check failing put the work in %q", lane)
	}
}
