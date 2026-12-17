package daemon

import (
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/registry"
)

func decisionAskFor(t *testing.T, r *registry.Registry, key, questionID string, revision int) registry.Ask {
	t.Helper()
	ref := registry.LedgerQuestionRef(key, registry.LedgerQuestion{ID: questionID, Decision: true, Revision: revision})
	for _, ask := range openLedgerAsks(t, r) {
		if ask.Ref == ref {
			return ask
		}
	}
	t.Fatalf("no open ask for %s revision %d in %+v", questionID, revision, openLedgerAsks(t, r))
	return registry.Ask{}
}

func TestADecisionReachesThePersonWithItsPinnedViewsAndIsAnsweredByRevision(t *testing.T) {
	d, r, handler, fake, _, p := questionDaemon(t)
	session := fake.sessions["s1"]
	server := mcpServer(t, d)
	agent := mcpSession(t, server, issueMCPToken(t, d, session))

	ledgerWrite(t, handler, "/api/v1/ledger/goal", ledgerGoalRequest{ProjectKey: p.key, SessionID: "s1", Name: "Corpus"}, nil)
	if _, _, err := d.ledgerStore().RecordUtterance(ledger.Utterance{ProjectKey: p.key, Ref: "claude-prompt:1", SpeakerID: "person", TargetID: "s1", Text: "run the full corpus", CapturedBy: ledger.CapturedByHook}); err != nil {
		t.Fatal(err)
	}
	attachReq := ledger.AttachRequest{ProjectKey: p.key, SessionID: "s1", UtteranceID: "claude-prompt:1", As: ledger.AsNewAsk, To: "widget-G1", Clauses: []string{"run the full corpus"}}
	if code, body := ledgerWrite(t, handler, "/api/v1/ledger/attach", attachReq, nil); code != 200 {
		t.Fatalf("attach status=%d body=%s", code, body)
	}
	var added ledger.WorkResult
	ledgerWrite(t, handler, "/api/v1/ledger/work", ledger.WorkRequest{ProjectKey: p.key, SessionID: "s1", Action: ledger.WorkAdd, ClauseID: "widget-C1", Text: "full run", Fields: ledger.WorkFields{Type: ledger.WorkModelRun}}, &added)
	item := added.Item.ID
	ledgerWrite(t, handler, "/api/v1/ledger/work", ledger.WorkRequest{ProjectKey: p.key, SessionID: "s1", Action: ledger.WorkClaim, ItemID: item}, nil)
	sections := map[string]string{}
	for _, name := range []string{"problem", "prior-art", "method", "dataset", "pilot", "cost", "examples", "splitting-example", "authority"} {
		sections[name] = name + " written"
	}
	if code, body := ledgerWrite(t, handler, "/api/v1/ledger/work", ledger.WorkRequest{ProjectKey: p.key, SessionID: "s1", Action: ledger.WorkScope, ItemID: item,
		Scope: &ledger.ScopeWrite{Sections: sections, Assumptions: []ledger.Assumption{{Claim: "full text is read", Check: "pilot log", Kill: true}}}}, nil); code != 200 {
		t.Fatalf("scope status=%d body=%s", code, body)
	}

	decision := map[string]any{"decides": "spending", "item": item, "views": []string{"method"},
		"questions": []map[string]any{{"question": "Run the full corpus?", "options": []map[string]any{{"label": "Run it", "does": "about 40 dollars"}, {"label": "Not yet"}}, "recommended": 0}}}
	if out, refused := callMCP(t, agent, "agenthail_ask", decision); !refused {
		t.Fatalf("a decision naming a view the conversation never showed was accepted: %v", out)
	}
	if _, err := d.views.Put("s1", "method", "Method", 200, []byte("<p>reader, extraction, comparison, judge</p>")); err != nil {
		t.Fatal(err)
	}
	out, refused := callMCP(t, agent, "agenthail_ask", decision)
	if refused || out["questionId"] == "" || out["revision"] != float64(1) || out["decider"] != "person" {
		t.Fatalf("decision = %v refused=%v", out, refused)
	}
	id := out["questionId"].(string)
	d.background.wait()
	first := decisionAskFor(t, r, p.key, id, 1)
	if first.RoutedTo != registry.AskToPerson || first.Questions[0].Options[0].Label != "Run it" || first.Questions[0].Recommended != "1" {
		t.Fatalf("ask = %+v", first)
	}
	if _, _, err := d.views.GetVersion("s1", "method", 1); err != nil {
		t.Fatalf("the decision's view is not kept: %v", err)
	}
	if _, err := d.views.Put("s1", "method", "Method", 200, []byte("<p>changed later</p>")); err != nil {
		t.Fatal(err)
	}
	if _, html, err := d.views.GetVersion("s1", "method", 1); err != nil || string(html) != "<p>reader, extraction, comparison, judge</p>" {
		t.Fatalf("pinned page = %q err=%v", html, err)
	}

	if _, err := d.ledgerStore().ActOnQuestion(ledger.QuestionRequest{ProjectKey: p.key, SessionID: "person", ByPerson: true, Action: ledger.QuestionComment, QuestionID: id, Comment: "which sources can't it open?"}, time.Now()); err != nil {
		t.Fatal(err)
	}
	out, refused = callMCP(t, agent, "agenthail_ask", map[string]any{"revise": id, "changed": "added the sources it can't open", "answers": []string{ledger.ShortID(id) + "-n1"}, "views": []string{"method"}})
	if refused || out["revision"] != float64(2) {
		t.Fatalf("revise = %v refused=%v", out, refused)
	}
	d.wakeLedgerAsks(p.key)
	d.background.wait()
	if gone, _, _ := r.Ask(first.ID); gone.State == registry.AskOpen {
		t.Fatalf("revision 1's ask is still open: %+v", gone)
	}
	if response := postActionAs(t, handler, "test-token", respondTo(first, `{"choices":["1"]}`)); response.Code != 409 {
		t.Fatalf("an answer to revision 1 status=%d body=%s, want it stale", response.Code, response.Body.String())
	}
	second := decisionAskFor(t, r, p.key, id, 2)
	if response := postActionAs(t, handler, "test-token", respondTo(second, `{"choices":["1"]}`)); response.Code != 200 {
		t.Fatalf("answer status=%d body=%s", response.Code, response.Body.String())
	}
	if q := boardQuestion(t, p, id); q.State != ledger.QuestionAnswered || q.Answer != "Run it" || q.AnsweredRevision != 2 {
		t.Fatalf("question = %+v", q)
	}
}
