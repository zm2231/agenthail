package ledger_test

import (
	"testing"

	"github.com/zm2231/agenthail/internal/ledger"
)

func submitted(t *testing.T, s *ledger.Store, text, by string) string {
	t.Helper()
	id := work(t, s, ledger.WorkRequest{Action: ledger.WorkAdd, Text: text}).Item.ID
	work(t, s, ledger.WorkRequest{Action: ledger.WorkClaim, ItemID: id, SessionID: by})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: id, SessionID: by})
	return id
}

func TestAReviewOfAnOlderSubmitIsRefusedOnceTheItemIsSubmittedAgain(t *testing.T) {
	s := newStore(t)
	id := submitted(t, s, "export the report as CSV", holder)
	if item := ownItem(t, s, id); item.Submit != 1 {
		t.Fatalf("first submit = %d", item.Submit)
	}
	work(t, s, ledger.WorkRequest{Action: ledger.WorkReject, ItemID: id, SessionID: "reviewer", Reason: "the header row is missing"})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: id, SessionID: holder})

	read := map[string]int{id: 1}
	workRefused(t, s, ledger.WorkRequest{Action: ledger.WorkApprove, ItemID: id, SessionID: "reviewer", Submits: read}, id+" was sent back and submitted again since submit 1, the one you read; it is on submit 2 now")
	workRefused(t, s, ledger.WorkRequest{Action: ledger.WorkReject, ItemID: id, SessionID: "reviewer", Reason: "still no header", Submits: read}, "since submit 1")
	if item := ownItem(t, s, id); item.State != ledger.WorkInReview || item.Submit != 2 {
		t.Fatalf("after refused reviews of an older submit = %+v", item)
	}

	work(t, s, ledger.WorkRequest{Action: ledger.WorkApprove, ItemID: id, SessionID: "reviewer", Submits: map[string]int{id: 2}})
	workRefused(t, s, ledger.WorkRequest{Action: ledger.WorkReject, ItemID: id, SessionID: "other", Reason: "too late", Submits: map[string]int{id: 2}}, id+" was approved after submit 2")
}

func TestAReviewWithoutSubmitsDecidesWhateverIsInReview(t *testing.T) {
	s := newStore(t)
	id := submitted(t, s, "export the report as CSV", holder)
	work(t, s, ledger.WorkRequest{Action: ledger.WorkReject, ItemID: id, SessionID: "reviewer", Reason: "the header row is missing"})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: id, SessionID: holder})
	if item := work(t, s, ledger.WorkRequest{Action: ledger.WorkApprove, ItemID: id, SessionID: "reviewer"}).Item; item.State != ledger.WorkDone {
		t.Fatalf("approve without submits = %+v", item)
	}
}

func TestABatchApprovalWithOneMovedItemApprovesNone(t *testing.T) {
	s := newStore(t)
	kept := submitted(t, s, "export the report as CSV", holder)
	moved := submitted(t, s, "email the report weekly", "helper")
	work(t, s, ledger.WorkRequest{Action: ledger.WorkReject, ItemID: moved, SessionID: "reviewer", Reason: "pick the day"})

	workRefused(t, s, ledger.WorkRequest{Action: ledger.WorkApprove, ItemIDs: []string{kept, moved}, SessionID: "reviewer", Submits: map[string]int{kept: 1, moved: 1}}, moved+" was sent back after submit 1")
	workRefused(t, s, ledger.WorkRequest{Action: ledger.WorkApprove, ItemIDs: []string{kept, moved}, SessionID: "reviewer", Submits: map[string]int{kept: 1}}, "submits names no submit for "+moved)
	if item := ownItem(t, s, kept); item.State != ledger.WorkInReview {
		t.Fatalf("an item approved with a moved one = %+v", item)
	}
	workRefused(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: kept, SessionID: holder, Submits: map[string]int{kept: 1}}, "only approve and reject take it")
}

func TestAFeatureApprovalIsRefusedWhenAnItemJoinedOrMovedUnderItSinceItWasRead(t *testing.T) {
	s := newStore(t)
	goal := feature(t, s, ledger.WorkRequest{Text: "Reports reach the team"}).Item.ID
	work(t, s, ledger.WorkRequest{Action: ledger.WorkClaim, ItemID: goal, SessionID: "builder"})
	scopeAll(t, s, goal, "builder")
	csv := underway(t, s, goal, "export the report as CSV", holder)
	work(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: csv, SessionID: holder})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: goal, SessionID: "builder"})
	read := map[string]int{goal: 1, csv: 1}

	mail := underway(t, s, goal, "email the report weekly", "helper")
	work(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: mail, SessionID: "helper"})
	approve := ledger.WorkRequest{Action: ledger.WorkApprove, ItemID: goal, SessionID: "reviewer", Submits: read}
	workRefused(t, s, approve, mail+" went into review under "+goal+" after the submits you read")

	read[mail] = 1
	work(t, s, ledger.WorkRequest{Action: ledger.WorkReject, ItemID: csv, SessionID: "reviewer", Reason: "the header row is missing"})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: csv, SessionID: holder})
	workRefused(t, s, approve, csv+" was sent back and submitted again since submit 1")
	for _, id := range []string{goal, csv, mail} {
		if item := ownItem(t, s, id); item.State != ledger.WorkInReview {
			t.Fatalf("a refused feature approval moved %s: %+v", id, item)
		}
	}

	read[csv] = 2
	if approved := work(t, s, approve); len(approved.Items) != 3 {
		t.Fatalf("approving the feature on the submits read = %+v", approved)
	}
}
