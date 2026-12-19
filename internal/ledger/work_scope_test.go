package ledger_test

import (
	"encoding/json"
	"slices"
	"strings"
	"testing"

	"github.com/zm2231/agenthail/internal/ledger"
)

func runAsk(t *testing.T, s *ledger.Store) {
	t.Helper()
	capture(t, s, project, "claude-prompt:1", "run the full corpus once the method is right")
	g := goal(t, s, "Corpus")
	attach(t, s, ledger.AttachRequest{UtteranceID: "claude-prompt:1", As: ledger.AsNewAsk, To: g, Clauses: []string{"run the full corpus"}})
}

func TestAModelRunCannotBeSubmittedUntilItsTypeIsScoped(t *testing.T) {
	s := newStore(t)
	runAsk(t, s)
	work(t, s, ledger.WorkRequest{Action: ledger.WorkAdd, ClauseID: "widget-C1", Text: "full corpus run", Fields: ledger.WorkFields{Type: ledger.WorkModelRun}})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkClaim, ItemID: "widget-W1"})

	workRefused(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: "widget-W1"}, "is a model-run and is not scoped yet")
	item, _ := board(t, s).WorkItem("widget-W1")
	for _, want := range []string{"the method", "the dataset", "a pilot", "the cost", "kill", "two readings"} {
		if !slices.ContainsFunc(item.ScopeMissing, func(m string) bool { return strings.Contains(m, want) }) {
			t.Fatalf("missing %v, want it to name %q", item.ScopeMissing, want)
		}
	}

	workRefused(t, s, ledger.WorkRequest{Action: ledger.WorkScope, ItemID: "widget-W1", SessionID: "other", Scope: &ledger.ScopeWrite{Sections: map[string]string{"method": "x"}}}, "its holder scopes it")
	workRefused(t, s, ledger.WorkRequest{Action: ledger.WorkScope, ItemID: "widget-W1", Scope: &ledger.ScopeWrite{Sections: map[string]string{"vibes": "x"}}}, `"vibes" is not a section`)
	workRefused(t, s, ledger.WorkRequest{Action: ledger.WorkScope, ItemID: "widget-W1", Scope: &ledger.ScopeWrite{Assumptions: []ledger.Assumption{{Claim: "the reader opens full text"}}}}, "cheapest check")

	scoped := work(t, s, ledger.WorkRequest{Action: ledger.WorkScope, ItemID: "widget-W1", Scope: &ledger.ScopeWrite{
		Sections: map[string]string{"problem": "the earlier run read excerpts", "prior-art": "pipeline map says full text", "method": "reader, extraction, action comparison, judge",
			"dataset": "412 sources, 9 missing, hashes listed", "pilot": "contrary action reopened the judgment", "cost": "about 40 dollars", "authority": "run once; stop above 60 dollars"},
		Assumptions: []ledger.Assumption{{Claim: "the reader opens full text for every source", Check: "count excerpt reads in the pilot log", Kill: true}},
	}})
	if !strings.Contains(scoped.Readback, "still missing") || !strings.Contains(scoped.Readback, "examples") {
		t.Fatalf("examples come from the ask, which has none yet: %q", scoped.Readback)
	}
	attach(t, s, ledger.AttachRequest{As: ledger.AsExample, To: "widget-A1", Source: ledger.SourceProposed, SessionID: "helper", Clauses: []string{"same speech, a contrary action"},
		Readings: []ledger.ExampleReading{{Reading: "speech decides", Predicts: "rating unchanged"}, {Reading: "conduct counts", Predicts: "rating reopens"}}})
	item, _ = board(t, s).WorkItem("widget-W1")
	if len(item.ScopeMissing) != 0 || item.Assumptions[0].ID != "A1" || item.Assumptions[0].Status != ledger.AssumptionUnverified || !item.Assumptions[0].Kill {
		t.Fatalf("item = %+v", item)
	}
	workRefused(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: "widget-W1"}, "counts once the person adopts it")
	capture(t, s, project, "claude-prompt:2", "yes, that's the case that matters")
	attach(t, s, ledger.AttachRequest{UtteranceID: "claude-prompt:2", As: ledger.AsReacts, To: "widget-C2", Adopt: true})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: "widget-W1"})
}

func TestTasksAndItemsFromBeforeTheProcedureNeedNoScoping(t *testing.T) {
	s := newStore(t)
	runAsk(t, s)
	work(t, s, ledger.WorkRequest{Action: ledger.WorkAdd, ClauseID: "widget-C1", Text: "rename a flag"})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkClaim, ItemID: "widget-W1"})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: "widget-W1"})

	data, _ := json.Marshal(ledger.WorkItemPayload{ItemID: "widget-W2", ClauseID: "widget-C1", Text: "an older feature", CreatedBy: "s1", WorkFields: ledger.WorkFields{Type: ledger.WorkFeature}})
	if _, err := s.AppendEvent(ledger.Event{ProjectKey: project, Type: ledger.EventWorkItem, Payload: data}); err != nil {
		t.Fatal(err)
	}
	work(t, s, ledger.WorkRequest{Action: ledger.WorkClaim, ItemID: "widget-W2"})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: "widget-W2"})
}

func TestAProjectAddsSectionsToAType(t *testing.T) {
	s := newStore(t)
	runAsk(t, s)
	workRefused(t, s, ledger.WorkRequest{Action: ledger.WorkProcedure, Fields: ledger.WorkFields{Type: ledger.WorkBug}, Procedure: []string{"repro-video"}}, "lead")
	work(t, s, ledger.WorkRequest{Action: ledger.WorkProcedure, AsLead: true, Fields: ledger.WorkFields{Type: ledger.WorkBug}, Procedure: []string{"repro-video"}})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkAdd, Text: "crash on open", Fields: ledger.WorkFields{Type: ledger.WorkBug}})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkClaim, ItemID: "widget-W1"})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkScope, ItemID: "widget-W1", Scope: &ledger.ScopeWrite{Sections: map[string]string{
		"problem": "opening crashes", "current-behavior": "crash", "before-after": "crash, then opens", "preserve": "open speed", "examples": "open a 2 GB file: it opens"}}})
	workRefused(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: "widget-W1"}, "repro-video")
	work(t, s, ledger.WorkRequest{Action: ledger.WorkScope, ItemID: "widget-W1", Scope: &ledger.ScopeWrite{Sections: map[string]string{"repro-video": "view: crash-repro v1"}}})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: "widget-W1"})
}

func scopeAll(t *testing.T, s *ledger.Store, id, session string) {
	t.Helper()
	sections := map[string]string{}
	for _, name := range []string{"problem", "prior-art", "current-behavior", "before-after", "preserve", "examples", "splitting-example", "method", "dataset", "pilot", "cost", "alternatives", "authority"} {
		sections[name] = name + " written"
	}
	work(t, s, ledger.WorkRequest{Action: ledger.WorkScope, ItemID: id, SessionID: session, Scope: &ledger.ScopeWrite{Sections: sections,
		Assumptions: []ledger.Assumption{{Claim: "it holds", Check: "look", Kill: true}}}})
}

func TestPartsOfAScopedFeatureNeedNoScopingOfTheirOwn(t *testing.T) {
	s := newStore(t)
	goal := feature(t, s, ledger.WorkRequest{Text: "Imports run in the window you pick"}).Item.ID
	work(t, s, ledger.WorkRequest{Action: ledger.WorkClaim, ItemID: goal, SessionID: "builder"})
	part := feature(t, s, ledger.WorkRequest{Text: "The window survives a restart", Fields: ledger.WorkFields{Parent: goal}}).Item.ID
	if item, _ := board(t, s).WorkItem(part); len(item.ScopeMissing) == 0 {
		t.Fatal("a part of an unscoped feature still needs scoping")
	}
	scopeAll(t, s, goal, "builder")
	if item, _ := board(t, s).WorkItem(part); len(item.ScopeMissing) != 0 {
		t.Fatalf("a part of a scoped feature is covered by it: %v", item.ScopeMissing)
	}
}

func TestAnAssumptionIDIsNeverReusedAfterADrop(t *testing.T) {
	s := newStore(t)
	runAsk(t, s)
	work(t, s, ledger.WorkRequest{Action: ledger.WorkAdd, ClauseID: "widget-C1", Text: "run", Fields: ledger.WorkFields{Type: ledger.WorkModelRun}})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkClaim, ItemID: "widget-W1"})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkScope, ItemID: "widget-W1", Scope: &ledger.ScopeWrite{Assumptions: []ledger.Assumption{{Claim: "one", Check: "c"}, {Claim: "two", Check: "c"}}}})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkScope, ItemID: "widget-W1", Scope: &ledger.ScopeWrite{Drop: []string{"A1"}}})
	work(t, s, ledger.WorkRequest{Action: ledger.WorkScope, ItemID: "widget-W1", Scope: &ledger.ScopeWrite{Assumptions: []ledger.Assumption{{Claim: "three", Check: "c"}}}})
	item, _ := board(t, s).WorkItem("widget-W1")
	if len(item.Assumptions) != 2 || item.Assumptions[0].ID != "A2" || item.Assumptions[0].Claim != "two" || item.Assumptions[1].ID != "A3" {
		t.Fatalf("assumptions = %+v", item.Assumptions)
	}
}
