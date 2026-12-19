package ledger_test

import (
	"strings"
	"testing"

	"github.com/zm2231/agenthail/internal/ledger"
)

func TestAnAskCarriesWhatMustStayAndExamplesThatTellReadingsApart(t *testing.T) {
	s := newStore(t)
	capture(t, s, project, "claude-prompt:1", "questions should stop blocking the agent")
	capture(t, s, project, "claude-prompt:2", "but a permission prompt still has to block its tool call")
	capture(t, s, project, "claude-prompt:3", "if I message an agent with an open question it should get my message")
	g := goal(t, s, "Decisions")
	attach(t, s, ledger.AttachRequest{UtteranceID: "claude-prompt:1", As: ledger.AsNewAsk, To: g, Clauses: []string{"questions stop holding the turn"}})

	kept := attach(t, s, ledger.AttachRequest{UtteranceID: "claude-prompt:2", As: ledger.AsPreserves, To: "widget-A1", Clauses: []string{"a permission prompt blocks its one tool call"}})
	if !strings.Contains(kept.Readback, "+1 preserve on widget-A1") {
		t.Fatalf("readback = %q", kept.Readback)
	}
	example := attach(t, s, ledger.AttachRequest{UtteranceID: "claude-prompt:3", As: ledger.AsExample, To: "widget-A1",
		Clauses: []string{"the person messages an agent whose question is open"}, Expected: "the message is delivered and the question stays open"})
	if !strings.Contains(example.Readback, "+1 example on widget-A1") {
		t.Fatalf("readback = %q", example.Readback)
	}
	splitting := attach(t, s, ledger.AttachRequest{As: ledger.AsExample, To: "widget-A1", Source: ledger.SourceProposed, SessionID: "helper",
		Clauses: []string{"a permission prompt is open when the person messages"},
		Readings: []ledger.ExampleReading{
			{Reading: "every open ask blocks", Predicts: "the message waits"},
			{Reading: "an approval blocks only its operation", Predicts: "the message is delivered; the tool call stays held"},
		}})
	if !strings.Contains(splitting.Readback, "binds once the person adopts it") {
		t.Fatalf("a proposed example binds no one: %q", splitting.Readback)
	}

	b := board(t, s)
	if c := clause(t, b, "widget-C2"); c.Kind != ledger.ClauseKindPreserve || c.Source != ledger.SourceStated {
		t.Fatalf("preserve = %+v", c)
	}
	if c := clause(t, b, "widget-C3"); c.Kind != ledger.ClauseKindExample || c.Expected != "the message is delivered and the question stays open" {
		t.Fatalf("example = %+v", c)
	}
	if c := clause(t, b, "widget-C4"); c.Kind != ledger.ClauseKindExample || len(c.Readings) != 2 || c.Readings[1].Predicts != "the message is delivered; the tool call stays held" || c.ProposedBy != "helper" {
		t.Fatalf("splitting example = %+v", c)
	}
}

func TestAnExampleIsOneSituationWithAResultOrReadingsThatDisagree(t *testing.T) {
	s := newStore(t)
	capture(t, s, project, "claude-prompt:1", "build search")
	capture(t, s, project, "claude-prompt:2", "typing cat finds cats")
	g := goal(t, s, "Search")
	attach(t, s, ledger.AttachRequest{UtteranceID: "claude-prompt:1", As: ledger.AsNewAsk, To: g, Clauses: []string{"build search"}})

	refused(t, s, ledger.AttachRequest{UtteranceID: "claude-prompt:2", As: ledger.AsExample, To: "widget-A1", Clauses: []string{"typing cat"}}, "needs --expected")
	refused(t, s, ledger.AttachRequest{UtteranceID: "claude-prompt:2", As: ledger.AsExample, To: "widget-A1", Clauses: []string{"a", "b"}, Expected: "x"}, "takes one --clause")
	refused(t, s, ledger.AttachRequest{UtteranceID: "claude-prompt:2", As: ledger.AsExample, To: "widget-A1", Clauses: []string{"typing cat"},
		Readings: []ledger.ExampleReading{{Reading: "prefix", Predicts: "cats"}}}, "one --reading tells nothing apart")
	refused(t, s, ledger.AttachRequest{UtteranceID: "claude-prompt:2", As: ledger.AsExample, To: "widget-A1", Clauses: []string{"typing cat"},
		Readings: []ledger.ExampleReading{{Reading: "prefix"}, {Reading: "exact", Predicts: "cat"}}}, "a --reading is")
	refused(t, s, ledger.AttachRequest{UtteranceID: "claude-prompt:2", As: ledger.AsExample, To: "project", Clauses: []string{"typing cat"}, Expected: "cats"}, "needs --to <ask>")
	onClause := attach(t, s, ledger.AttachRequest{UtteranceID: "claude-prompt:2", As: ledger.AsExample, To: "widget-C1", Clauses: []string{"typing cat"}, Expected: "cats"})
	if !strings.Contains(onClause.Readback, "+1 example on widget-A1") {
		t.Fatalf("an example on a clause goes on its ask: %q", onClause.Readback)
	}
	refused(t, s, ledger.AttachRequest{UtteranceID: "claude-prompt:2", As: ledger.AsExtends, To: "widget-A1", Clauses: []string{"typing cat"}, Expected: "cats"}, "they go with --as example")
	refused(t, s, ledger.AttachRequest{UtteranceID: "claude-prompt:2", As: ledger.AsPreserves, To: "project", Clauses: []string{"x"}}, "needs --to <ask>")
}
