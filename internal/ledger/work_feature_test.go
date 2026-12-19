package ledger_test

import (
	"strings"
	"testing"

	"github.com/zm2231/agenthail/internal/ledger"
)

func feature(t *testing.T, s *ledger.Store, req ledger.WorkRequest) ledger.WorkResult {
	t.Helper()
	req.Action, req.Fields.Type = ledger.WorkAdd, ledger.WorkFeature
	return work(t, s, req)
}

func underway(t *testing.T, s *ledger.Store, parent, text, by string) string {
	t.Helper()
	id := work(t, s, ledger.WorkRequest{Action: ledger.WorkAdd, Text: text, Fields: ledger.WorkFields{Parent: parent}}).Item.ID
	work(t, s, ledger.WorkRequest{Action: ledger.WorkClaim, ItemID: id, SessionID: by})
	return id
}

func TestAFeatureIsApprovedWithItsFinishedItemsOnTheFeaturesOwnLiveCheck(t *testing.T) {
	s := newStore(t)
	searchAsk(t, s)
	goal := feature(t, s, ledger.WorkRequest{ClauseID: "widget-C1", Text: "Search finds notes by any word"}).Item.ID
	work(t, s, ledger.WorkRequest{Action: ledger.WorkClaim, ItemID: goal, SessionID: "builder"})
	scopeAll(t, s, goal, "builder")
	index := underway(t, s, goal, "add the index", holder)
	endpoint := underway(t, s, goal, "wire the endpoint", "helper")
	if item := ownItem(t, s, endpoint); item.ClauseID != "widget-C1" {
		t.Fatalf("an item under an asked feature = %+v", item)
	}
	work(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: index, SessionID: holder})

	workRefused(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: goal, SessionID: "builder"}, endpoint+" in_progress")
	work(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: endpoint, SessionID: "helper"})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: goal, SessionID: "builder"})

	approve := ledger.WorkRequest{Action: ledger.WorkApprove, ItemID: goal, SessionID: "lead", AsLead: true}
	workRefused(t, s, approve, goal+" needs a brief")
	work(t, s, ledger.WorkRequest{Action: ledger.WorkBrief, ItemID: goal, SessionID: "builder", Brief: &ledger.Brief{Changed: "Search finds a note by any word in it", See: "Type a word from a note into search", Checked: "Searched for three words on the live app; each found its note"}})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkProof, ItemID: goal, SessionID: "lead", AsLead: true,
		Proof: &ledger.ProofWrite{Op: "add", OperationID: "live-search", Step: ledger.ProofStep{Title: "search on the live app", Expected: "each word finds its note", Observed: "all three found", Outcome: "pass"}}})

	late := underway(t, s, goal, "rank the results", "helper")
	workRefused(t, s, approve, goal+" still has work under way: "+late+" in_progress")
	for _, id := range []string{index, endpoint} {
		if item := ownItem(t, s, id); item.State != ledger.WorkInReview {
			t.Fatalf("a refused feature approval moved %s: %+v", id, item)
		}
	}
	work(t, s, ledger.WorkRequest{Action: ledger.WorkClose, ItemID: late, SessionID: "helper", Reason: "obsolete: ranking moves to its own feature"})

	approved := work(t, s, approve)
	if len(approved.Items) != 3 || approved.Item.ID != goal || approved.Item.State != ledger.WorkDone || approved.Item.ReviewedFor != ledger.ReviewedForPerson {
		t.Fatalf("approving the feature = %+v", approved)
	}
	for _, id := range []string{index, endpoint} {
		item := ownItem(t, s, id)
		if item.State != ledger.WorkDone || item.Reviewer != "lead" || item.ReviewedFor != ledger.ReviewedForPerson || lastText(item) != "approved by lead for the person with "+goal {
			t.Fatalf("%s approved with its feature = %+v", id, item)
		}
	}
}

func TestAnItemsHolderCannotApproveItThroughItsFeature(t *testing.T) {
	s := newStore(t)
	goal := feature(t, s, ledger.WorkRequest{Text: "Imports run in the window you pick"}).Item.ID
	work(t, s, ledger.WorkRequest{Action: ledger.WorkClaim, ItemID: goal, SessionID: "builder"})
	scopeAll(t, s, goal, "builder")
	theirs := underway(t, s, goal, "wait for the window", "helper")
	mine := underway(t, s, goal, "store the window", "lead")
	for _, step := range []struct{ id, by string }{{mine, "lead"}, {theirs, "helper"}, {goal, "builder"}} {
		work(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: step.id, SessionID: step.by})
	}
	workRefused(t, s, ledger.WorkRequest{Action: ledger.WorkApprove, ItemID: goal, SessionID: "lead"}, mine+" was done by lead")
	if item := ownItem(t, s, theirs); item.State != ledger.WorkInReview {
		t.Fatalf("a refused feature approval moved %s: %+v", theirs, item)
	}
	if approved := work(t, s, ledger.WorkRequest{Action: ledger.WorkApprove, ItemID: goal, SessionID: "reviewer"}); len(approved.Items) != 3 || approved.Item.ReviewedFor != "" {
		t.Fatalf("found work approved through its feature = %+v", approved)
	}
}

func TestAskedWorkUnderAFoundFeatureIsApprovedForThePerson(t *testing.T) {
	s := newStore(t)
	searchAsk(t, s)
	goal := feature(t, s, ledger.WorkRequest{Text: "Search is fast"}).Item.ID
	work(t, s, ledger.WorkRequest{Action: ledger.WorkClaim, ItemID: goal, SessionID: "builder"})
	scopeAll(t, s, goal, "builder")
	asked := work(t, s, ledger.WorkRequest{Action: ledger.WorkAdd, ClauseID: "widget-C1", Text: "find notes by any word"}).Item.ID
	work(t, s, ledger.WorkRequest{Action: ledger.WorkEdit, ItemID: asked, Change: ledger.WorkChange{Parent: &goal}})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkClaim, ItemID: asked, SessionID: holder})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: asked, SessionID: holder})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: goal, SessionID: "builder"})
	workRefused(t, s, ledger.WorkRequest{Action: ledger.WorkApprove, ItemID: goal, SessionID: "reviewer"}, goal+" is work the person asked for")
	if item := ownItem(t, s, asked); item.State != ledger.WorkInReview {
		t.Fatalf("asked work after a refused approval of its feature = %+v", item)
	}
	work(t, s, ledger.WorkRequest{Action: ledger.WorkBrief, ItemID: goal, SessionID: "builder", Brief: &ledger.Brief{Changed: "Search finds a note by any word in it", See: "Type a word from a note into search", Checked: "Searched for three words on the live app; each found its note"}})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkProof, ItemID: goal, SessionID: "lead", AsLead: true,
		Proof: &ledger.ProofWrite{Op: "add", OperationID: "live-search", Step: ledger.ProofStep{Title: "search on the live app", Expected: "each word finds its note", Observed: "all three found", Outcome: "pass"}}})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkApprove, ItemID: goal, SessionID: "lead", AsLead: true})
	if item := ownItem(t, s, asked); item.State != ledger.WorkDone || item.ReviewedFor != ledger.ReviewedForPerson || lastText(item) != "approved by lead for the person with "+goal {
		t.Fatalf("asked work approved with its found feature = %+v", item)
	}
}

func TestThePersonsWordsApproveAFeatureAndTheItemsInReviewUnderIt(t *testing.T) {
	s := newStore(t)
	goal := feature(t, s, ledger.WorkRequest{Text: "Imports run in the window you pick"}).Item.ID
	work(t, s, ledger.WorkRequest{Action: ledger.WorkClaim, ItemID: goal, SessionID: "builder"})
	scopeAll(t, s, goal, "builder")
	child := underway(t, s, goal, "store the window", "helper")
	work(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: child, SessionID: "helper"})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: goal, SessionID: "builder"})
	capture(t, s, project, "claude-prompt:9", "ship the import window")
	approved := work(t, s, ledger.WorkRequest{Action: ledger.WorkApprove, ItemID: goal, UtteranceID: "claude-prompt:9"})
	if len(approved.Items) != 2 || ownItem(t, s, child).Reviewer != "person" || approved.Item.Reviewer != "person" {
		t.Fatalf("the person's approval of the feature = %+v", approved)
	}
}

func TestWorkLandsUnderAFeatureAndTheLedgerSaysWhenItDoesNot(t *testing.T) {
	s := newStore(t)
	searchAsk(t, s)
	goal := feature(t, s, ledger.WorkRequest{ClauseID: "widget-C1", Text: "Search finds notes by any word"}).Item.ID
	index := underway(t, s, goal, "add the index", holder)

	found := work(t, s, ledger.WorkRequest{Action: ledger.WorkAdd, Text: "the index test is flaky", Fields: ledger.WorkFields{From: index}})
	if found.Item.Parent != goal || found.Item.ClauseID != "" || found.Item.From != index {
		t.Fatalf("work found in an item under a feature = %+v", found.Item)
	}

	flat := work(t, s, ledger.WorkRequest{Action: ledger.WorkAdd, Text: "write the docs"})
	if !strings.Contains(flat.Readback, "Open features: "+goal+" (Search finds notes by any word)") {
		t.Fatalf("adding work under no feature reads back %q", flat.Readback)
	}
	if opened := feature(t, s, ledger.WorkRequest{Text: "Docs explain search"}); strings.Contains(opened.Readback, "Open features") {
		t.Fatalf("opening a feature reads back %q", opened.Readback)
	}

	pile := work(t, s, ledger.WorkRequest{Action: ledger.WorkAdd, Text: "everything else"}).Item.ID
	var last ledger.WorkResult
	for i := range 10 {
		last = work(t, s, ledger.WorkRequest{Action: ledger.WorkAdd, Text: "chore " + string(rune('a'+i)), Fields: ledger.WorkFields{Parent: pile}})
		if i < 8 && strings.Contains(last.Readback, "group them into features") {
			t.Fatalf("item %d under one parent was nudged: %q", i+1, last.Readback)
		}
	}
	if !strings.Contains(last.Readback, pile+" has 10 items directly under it; group them into features") {
		t.Fatalf("the tenth item under one parent reads back %q", last.Readback)
	}

	moved := work(t, s, ledger.WorkRequest{Action: ledger.WorkEdit, ItemIDs: []string{flat.Item.ID, last.Item.ID}, Change: ledger.WorkChange{Parent: &goal}})
	if len(moved.Items) != 2 || ownItem(t, s, flat.Item.ID).Parent != goal || ownItem(t, s, last.Item.ID).Parent != goal {
		t.Fatalf("moving two items under a feature = %+v", moved)
	}
	text := "renamed"
	workRefused(t, s, ledger.WorkRequest{Action: ledger.WorkEdit, ItemIDs: []string{flat.Item.ID, last.Item.ID}, Change: ledger.WorkChange{Text: &text}}, "only moves them under a parent")
}

func TestOneApprovalOfAFeatureFinishesTheFeaturesUnderItInOneEvent(t *testing.T) {
	s := newStore(t)
	goal := feature(t, s, ledger.WorkRequest{Text: "Imports run in the window you pick"}).Item.ID
	work(t, s, ledger.WorkRequest{Action: ledger.WorkClaim, ItemID: goal, SessionID: "builder"})
	scopeAll(t, s, goal, "builder")
	part := feature(t, s, ledger.WorkRequest{Text: "The window survives a restart", Fields: ledger.WorkFields{Parent: goal}}).Item.ID
	work(t, s, ledger.WorkRequest{Action: ledger.WorkClaim, ItemID: part, SessionID: "builder"})
	deep := underway(t, s, part, "store the window", "helper")
	work(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: deep, SessionID: "helper"})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: part, SessionID: "builder"})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: goal, SessionID: "builder"})

	before, err := s.Events(project, 0, 1000)
	if err != nil {
		t.Fatal(err)
	}
	approved := work(t, s, ledger.WorkRequest{Action: ledger.WorkApprove, ItemID: goal, SessionID: "reviewer"})
	after, err := s.Events(project, 0, 1000)
	if err != nil {
		t.Fatal(err)
	}
	if len(approved.Items) != 3 || len(after) != len(before)+1 {
		t.Fatalf("approving a feature with a feature under it = %+v in %d events", approved, len(after)-len(before))
	}
	rebuilt := ledger.NewBoard()
	for _, event := range after {
		if err := rebuilt.Apply(event); err != nil {
			t.Fatal(err)
		}
	}
	for _, id := range []string{part, deep} {
		if item, _ := rebuilt.WorkItem(id); item.State != ledger.WorkDone || item.Reviewer != "reviewer" || lastText(item) != "reviewed by reviewer with "+goal {
			t.Fatalf("%s on a board rebuilt from the events = %+v", id, item)
		}
	}
}

func TestOneUtteranceApprovesAFeatureAndOtherWorkNamedWithIt(t *testing.T) {
	s := newStore(t)
	goal := feature(t, s, ledger.WorkRequest{Text: "Imports run in the window you pick"}).Item.ID
	work(t, s, ledger.WorkRequest{Action: ledger.WorkClaim, ItemID: goal, SessionID: "builder"})
	scopeAll(t, s, goal, "builder")
	child := underway(t, s, goal, "store the window", "helper")
	other := underway(t, s, "", "fix the import log", "helper")
	stray := underway(t, s, "", "rename the import button", "helper")
	for _, step := range []struct{ id, by string }{{child, "helper"}, {goal, "builder"}, {other, "helper"}, {stray, "helper"}} {
		work(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: step.id, SessionID: step.by})
	}
	capture(t, s, project, "claude-prompt:9", "ship the import window and the log fix")
	approved := work(t, s, ledger.WorkRequest{Action: ledger.WorkApprove, ItemIDs: []string{other, goal}, UtteranceID: "claude-prompt:9"})
	if len(approved.Items) != 3 {
		t.Fatalf("approving a feature, its item and other work with one utterance = %+v", approved)
	}
	for _, id := range []string{goal, child, other} {
		if item := ownItem(t, s, id); item.State != ledger.WorkDone || item.Reviewer != "person" {
			t.Fatalf("%s approved with the person's words = %+v", id, item)
		}
	}
	workRefused(t, s, ledger.WorkRequest{Action: ledger.WorkApprove, ItemID: stray, UtteranceID: "claude-prompt:9"}, "already recorded the person's review")
}

func TestAFeatureIsAOneLineGoal(t *testing.T) {
	s := newStore(t)
	workRefused(t, s, ledger.WorkRequest{Action: ledger.WorkAdd, Text: "Imports run\nin the window", Fields: ledger.WorkFields{Type: ledger.WorkFeature}}, "a feature is a plain one-line goal")
	task := work(t, s, ledger.WorkRequest{Action: ledger.WorkAdd, Text: "store the window\nand restore it"}).Item.ID
	toFeature := ledger.WorkFeature
	workRefused(t, s, ledger.WorkRequest{Action: ledger.WorkEdit, ItemID: task, Change: ledger.WorkChange{Type: &toFeature}}, "a feature is a plain one-line goal")
	goal := feature(t, s, ledger.WorkRequest{Text: "Imports run in the window you pick"}).Item.ID
	twoLines := "Imports run\rin the window"
	workRefused(t, s, ledger.WorkRequest{Action: ledger.WorkEdit, ItemID: goal, Change: ledger.WorkChange{Text: &twoLines}}, "a feature is a plain one-line goal")
}

func ownItem(t *testing.T, s *ledger.Store, id string) ledger.WorkItem {
	t.Helper()
	item, ok := board(t, s).WorkItem(id)
	if !ok {
		t.Fatalf("no %s", id)
	}
	return item
}
