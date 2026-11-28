package ledger_test

import (
	"strings"
	"testing"

	"github.com/zm2231/agenthail/internal/ledger"
)

func plainBrief() *ledger.Brief {
	return &ledger.Brief{Changed: "Search finds notes by any word in them", See: "Type a word from a note into the search box", Checked: "Searched three notes on the live app; each came up"}
}

func TestTheHolderWritesTheBriefThePersonReadsAndSendingWorkBackClearsIt(t *testing.T) {
	s := newStore(t)
	searchAsk(t, s)
	heldBy(t, s, "build search")

	workRefused(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: "widget-W1", SessionID: holder, Brief: &ledger.Brief{Changed: "Search works"}}, "a brief needs changed")
	submitted := work(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: "widget-W1", SessionID: holder, Brief: &ledger.Brief{Changed: "Search landed in 3fa9c21e", See: "See widget-W1", Checked: "Ran it"}})
	if !strings.Contains(submitted.Readback, "Warning") || !strings.Contains(submitted.Readback, "3fa9c21e") || !strings.Contains(submitted.Readback, "widget-W1") {
		t.Fatalf("a brief naming a commit and an item reads back %q", submitted.Readback)
	}
	if b := submitted.Item.Brief; b == nil || b.By != holder || b.Changed != "Search landed in 3fa9c21e" {
		t.Fatalf("brief after submit = %+v", b)
	}

	workRefused(t, s, ledger.WorkRequest{Action: ledger.WorkBrief, ItemID: "widget-W1", SessionID: "lead", Brief: plainBrief()}, "its holder writes the brief")
	rewritten := work(t, s, ledger.WorkRequest{Action: ledger.WorkBrief, ItemID: "widget-W1", SessionID: "lead", AsLead: true, Brief: plainBrief()})
	if b := rewritten.Item.Brief; b == nil || b.By != "lead" || b.See != plainBrief().See || strings.Contains(rewritten.Readback, "Warning") {
		t.Fatalf("the lead's brief = %+v, %q", b, rewritten.Readback)
	}

	sentBack := work(t, s, ledger.WorkRequest{Action: ledger.WorkReject, ItemID: "widget-W1", SessionID: "lead", Reason: "results are out of order"})
	if sentBack.Item.Brief != nil {
		t.Fatalf("work sent back kept the brief of the round before: %+v", sentBack.Item.Brief)
	}
	workRefused(t, s, ledger.WorkRequest{Action: ledger.WorkBrief, ItemID: "widget-W1", SessionID: "lead", AsLead: true, Brief: plainBrief()}, "its holder writes the brief")
	work(t, s, ledger.WorkRequest{Action: ledger.WorkBrief, ItemID: "widget-W1", SessionID: holder, Brief: plainBrief()})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: "widget-W1", SessionID: holder})

	rebuilt := ledger.NewBoard()
	events, err := s.Events(project, 0, 1000)
	if err != nil {
		t.Fatal(err)
	}
	for _, event := range events {
		if err := rebuilt.Apply(event); err != nil {
			t.Fatal(err)
		}
	}
	if item, _ := rebuilt.WorkItem("widget-W1"); item.Brief == nil || item.Brief.Changed != plainBrief().Changed || item.Brief.By != holder {
		t.Fatalf("a board rebuilt from the events reads %+v", item.Brief)
	}
}

func TestOnePersonUtteranceApprovesTheItemsNamedWithItAndNothingElse(t *testing.T) {
	s := newStore(t)
	searchAsk(t, s)
	items(t, s, "add the index", "wire the endpoint", "write the docs")
	for _, id := range []string{"widget-W1", "widget-W2", "widget-W3"} {
		work(t, s, ledger.WorkRequest{Action: ledger.WorkClaim, ItemID: id, SessionID: holder})
	}
	for _, id := range []string{"widget-W1", "widget-W2", "widget-W3"} {
		work(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: id, SessionID: holder})
	}
	capture(t, s, project, "claude-prompt:2", "approve the index and the endpoint")

	approved := work(t, s, ledger.WorkRequest{Action: ledger.WorkApprove, ItemIDs: []string{"widget-W1", "widget-W2"}, UtteranceID: "claude-prompt:2"})
	if len(approved.Items) != 2 || approved.Items[0].State != ledger.WorkDone || approved.Items[1].State != ledger.WorkDone || approved.Items[1].Reviewer != "person" {
		t.Fatalf("the batch = %+v", approved.Items)
	}
	workRefused(t, s, ledger.WorkRequest{Action: ledger.WorkApprove, ItemIDs: []string{"widget-W3"}, UtteranceID: "claude-prompt:2"}, "already recorded the person's review of widget-W1")
	workRefused(t, s, ledger.WorkRequest{Action: ledger.WorkApprove, ItemID: "widget-W3", UtteranceID: "claude-prompt:2"}, "already recorded the person's review of widget-W1")
	workRefused(t, s, ledger.WorkRequest{Action: ledger.WorkReject, ItemIDs: []string{"widget-W3"}, Reason: "no"}, "only for approve")

	byReviewer := approvedForThePerson(t, s, "widget-W3")
	if byReviewer.Item.State != ledger.WorkDone || byReviewer.Item.Reviewer != "reviewer" || byReviewer.Item.ReviewedFor != ledger.ReviewedForPerson {
		t.Fatalf("approved by a reviewer session = %+v", byReviewer.Item)
	}
}

func TestTheLeadAddsProofToAnItemInReviewItDoesNotHold(t *testing.T) {
	s := newStore(t)
	searchAsk(t, s)
	heldBy(t, s, "build search")
	step := func(asLead bool) ledger.WorkRequest {
		return ledger.WorkRequest{Action: ledger.WorkProof, ItemID: "widget-W1", SessionID: "lead", AsLead: asLead,
			Proof: &ledger.ProofWrite{Op: "add", OperationID: "op-1", Step: ledger.ProofStep{Title: "search on the live app", Expected: "notes come up", Observed: "three notes came up", Outcome: "pass"}}}
	}
	workRefused(t, s, step(true), "only the session holding widget-W1")
	work(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: "widget-W1", SessionID: holder})
	workRefused(t, s, step(false), "only the session holding widget-W1")
	if added := work(t, s, step(true)); len(added.Item.Proof) != 1 || added.Item.Proof[0].Outcome != "pass" {
		t.Fatalf("proof after the lead's step = %+v", added.Item.Proof)
	}
}

func approvedForThePerson(t *testing.T, s *ledger.Store, id string) ledger.WorkResult {
	t.Helper()
	work(t, s, ledger.WorkRequest{Action: ledger.WorkBrief, ItemID: id, SessionID: "reviewer", AsLead: true, Brief: plainBrief()})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkProof, ItemID: id, SessionID: "reviewer", AsLead: true,
		Proof: &ledger.ProofWrite{Op: "add", OperationID: "live-" + id, Step: ledger.ProofStep{Title: "search on the live app", Expected: "notes come up", Observed: "three notes came up", Outcome: "pass"}}})
	return work(t, s, ledger.WorkRequest{Action: ledger.WorkApprove, ItemID: id, SessionID: "reviewer", AsLead: true})
}

func TestTheLeadApprovesAskedWorkForThePersonOnlyWithABriefAndAPassingLiveCheckFromThisRound(t *testing.T) {
	s := newStore(t)
	searchAsk(t, s)
	heldBy(t, s, "build search")
	work(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: "widget-W1", SessionID: holder})
	approve := ledger.WorkRequest{Action: ledger.WorkApprove, ItemID: "widget-W1", SessionID: "lead", AsLead: true}
	live := func(id, outcome string) ledger.WorkRequest {
		return ledger.WorkRequest{Action: ledger.WorkProof, ItemID: "widget-W1", SessionID: "lead", AsLead: true,
			Proof: &ledger.ProofWrite{Op: "add", OperationID: id, Step: ledger.ProofStep{Title: "search on the live app", Expected: "notes come up", Observed: "three notes came up", Outcome: outcome}}}
	}

	workRefused(t, s, ledger.WorkRequest{Action: ledger.WorkApprove, ItemID: "widget-W1", SessionID: "lead"}, "work the person asked for")
	workRefused(t, s, approve, "needs a brief that says what was checked live and how (agenthail ledger work brief widget-W1 --changed ... --see ... --checked ...) and a passing proof step")
	work(t, s, ledger.WorkRequest{Action: ledger.WorkBrief, ItemID: "widget-W1", SessionID: "lead", AsLead: true, Brief: plainBrief()})
	work(t, s, live("live-1", "fail"))
	workRefused(t, s, approve, "widget-W1 needs a passing proof step from a live check in this review round")
	work(t, s, live("live-2", "pass"))
	work(t, s, ledger.WorkRequest{Action: ledger.WorkReject, ItemID: "widget-W1", SessionID: "lead", Reason: "results are out of order"})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: "widget-W1", SessionID: holder, Brief: plainBrief()})
	workRefused(t, s, approve, "widget-W1 needs a passing proof step from a live check in this review round")

	work(t, s, live("live-3", "pass"))
	approved := work(t, s, approve)
	if approved.Item.State != ledger.WorkDone || approved.Item.Reviewer != "lead" || approved.Item.ReviewedFor != ledger.ReviewedForPerson || lastText(approved.Item) != "approved by lead for the person" {
		t.Fatalf("approved for the person = %+v", approved.Item)
	}
	rebuilt := ledger.NewBoard()
	events, err := s.Events(project, 0, 1000)
	if err != nil {
		t.Fatal(err)
	}
	for _, event := range events {
		if err := rebuilt.Apply(event); err != nil {
			t.Fatal(err)
		}
	}
	if item, _ := rebuilt.WorkItem("widget-W1"); item.ReviewedFor != ledger.ReviewedForPerson || item.Reviewer != "lead" {
		t.Fatalf("a board rebuilt from the events reads %+v", item)
	}

	found := work(t, s, ledger.WorkRequest{Action: ledger.WorkAdd, Text: "fix the flaky index test"}).Item.ID
	work(t, s, ledger.WorkRequest{Action: ledger.WorkClaim, ItemID: found, SessionID: holder})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: found, SessionID: holder})
	if done := work(t, s, ledger.WorkRequest{Action: ledger.WorkApprove, ItemID: found, SessionID: "reviewer"}); done.Item.State != ledger.WorkDone || done.Item.ReviewedFor != "" {
		t.Fatalf("found work approved by a reviewer = %+v", done.Item)
	}
	workRefused(t, s, ledger.WorkRequest{Action: ledger.WorkLink, ItemID: found, ClauseID: "widget-C1"}, "was approved as found work; reopen it")
}

func lastText(item ledger.WorkItem) string {
	return item.Timeline[len(item.Timeline)-1].Text
}
