package daemon

import (
	"fmt"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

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

	detail := d.decisionDetailFor(first)
	if detail == nil || detail.Revision != 1 || !detail.Current || detail.Work == nil || detail.Work.ID != item || detail.Work.Sections["method"] != "method written" ||
		len(detail.Views) != 1 || detail.Views[0].Title != "Method" || !strings.Contains(detail.Views[0].URL, "version=1") ||
		detail.Intent == nil || len(detail.Intent.Words) == 0 || detail.Intent.Words[0].Text != "run the full corpus" {
		t.Fatalf("the decision as the person sees it = %+v", detail)
	}
	if response := postActionAs(t, handler, "test-token", fmt.Sprintf(`{"action":"decision-comment","sessionId":"s1","requestId":%q}`, first.ID)); response.Code != 400 {
		t.Fatalf("an empty comment status=%d body=%s", response.Code, response.Body.String())
	}
	comment := fmt.Sprintf(`{"action":"decision-comment","sessionId":"s1","requestId":%q,"message":"which sources can't it open?","quote":"reader, extraction","view":{"sessionId":"s1","name":"method","version":1}}`, first.ID)
	if response := postActionAs(t, handler, "test-token", comment); response.Code != 200 {
		t.Fatalf("comment status=%d body=%s", response.Code, response.Body.String())
	}
	if q := boardQuestion(t, p, id); len(q.Comments) != 1 || q.Comments[0].By != ledger.PersonActor || q.Comments[0].View == nil || q.Comments[0].Quote != "reader, extraction" {
		t.Fatalf("comment = %+v", q.Comments)
	}
	if response := postActionAs(t, handler, "test-token", respondTo(first, `{"choices":["1"]}`)); response.Code != 409 {
		t.Fatalf("an answer with an open comment status=%d body=%s, want a conflict", response.Code, response.Body.String())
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

	out, refused = callMCP(t, agent, "agenthail_ask", decision)
	if refused {
		t.Fatalf("a second decision refused: %v", out)
	}
	again := out["questionId"].(string)
	d.background.wait()
	third := decisionAskFor(t, r, p.key, again, 1)
	dismiss := func(note string) *httptest.ResponseRecorder {
		return postActionAs(t, handler, "test-token", fmt.Sprintf(`{"action":"dismiss-decision","sessionId":"s1","requestId":%q,"message":%q}`, third.ID, note))
	}
	if response := dismiss(""); response.Code != 400 {
		t.Fatalf("a dismissal with no reason status=%d body=%s", response.Code, response.Body.String())
	}
	if response := dismiss("the corpus changes next week"); response.Code != 200 {
		t.Fatalf("dismiss status=%d body=%s", response.Code, response.Body.String())
	}
	if q := boardQuestion(t, p, again); q.State != ledger.QuestionDismissed || q.Dismissed.Reason != "the corpus changes next week" || q.Dismissed.By != ledger.PersonActor {
		t.Fatalf("dismissed = %+v", q)
	}
	if got := noticesTo(t, r, "s1", "The person dismissed "+ledger.ShortID(again)+": the corpus changes next week"); got != 1 {
		t.Fatalf("asker told %d times", got)
	}
}

func TestARefusedDecisionKeepsNoViewAndAChangedViewIsRefused(t *testing.T) {
	d, _, handler, fake, _, p := questionDaemon(t)
	session := fake.sessions["s1"]
	agent := mcpSession(t, mcpServer(t, d), issueMCPToken(t, d, session))
	ledgerWrite(t, handler, "/api/v1/ledger/goal", ledgerGoalRequest{ProjectKey: p.key, SessionID: "s1", Name: "Corpus"}, nil)
	var added ledger.WorkResult
	ledgerWrite(t, handler, "/api/v1/ledger/work", ledger.WorkRequest{ProjectKey: p.key, SessionID: "s1", Action: ledger.WorkAdd, Text: "full run", Fields: ledger.WorkFields{Type: ledger.WorkModelRun}}, &added)
	ledgerWrite(t, handler, "/api/v1/ledger/work", ledger.WorkRequest{ProjectKey: p.key, SessionID: "s1", Action: ledger.WorkClaim, ItemID: added.Item.ID}, nil)
	if _, err := d.views.Put("s1", "method", "Method", 200, []byte("<p>first</p>")); err != nil {
		t.Fatal(err)
	}
	decision := map[string]any{"decides": "spending", "item": added.Item.ID, "views": []string{"method"},
		"questions": []map[string]any{{"question": "Run it?", "options": []map[string]any{{"label": "Run"}, {"label": "Wait"}}, "recommended": 0}}}
	if out, refused := callMCP(t, agent, "agenthail_ask", decision); !refused || !strings.Contains(fmt.Sprint(out), "not scoped yet") {
		t.Fatalf("an unscoped spending decision = %v refused=%v", out, refused)
	}
	if _, err := d.views.Put("s1", "method", "Method", 200, []byte("<p>second</p>")); err != nil {
		t.Fatal(err)
	}
	if _, _, err := d.views.GetVersion("s1", "method", 1); err == nil {
		t.Fatal("a refused decision left its view's first version kept")
	}
	if _, refusal := d.holdViews([]ledger.ViewPin{{SessionID: "s1", Name: "method", Version: 1}}); refusal == nil || !strings.Contains(refusal.Message, "changed while you asked") {
		t.Fatalf("holding a version that is gone = %+v", refusal)
	}
}

func TestOnlyThePersonsOwnActionsWriteAsThePerson(t *testing.T) {
	d, _, handler, _, _, p := questionDaemon(t)
	ledgerWrite(t, handler, "/api/v1/ledger/goal", ledgerGoalRequest{ProjectKey: p.key, SessionID: "s1", Name: "Corpus"}, nil)
	q := ask(t, handler, p, ledger.QuestionRequest{To: "project", Text: "which reader?", Kind: ledger.QuestionScope, DefaultAnswer: "full-text"})
	forged := map[string]any{"projectKey": p.key, "sessionId": "s1", "action": ledger.QuestionDismiss, "questionId": q.ID, "reason": "not needed", "byPerson": true}
	if code, body := ledgerWrite(t, handler, "/api/v1/ledger/question", forged, nil); code != http.StatusOK {
		t.Fatalf("dismiss status=%d body=%s", code, body)
	}
	if got := boardQuestion(t, p, q.ID); got.Dismissed == nil || got.Dismissed.By != "s1" {
		t.Fatalf("a request that claims byPerson was recorded as %+v", got.Dismissed)
	}
	if _, refusal := d.holdViews([]ledger.ViewPin{{SessionID: "elsewhere", Name: "method", Version: 1}}); refusal == nil || !strings.Contains(refusal.Message, "another computer or none") {
		t.Fatalf("a view of no local session = %+v", refusal)
	}
}
