package daemon

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/url"
	"strconv"
	"strings"

	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/registry"
)

type personLedgerWriteKey struct{}

var errNotThePersonsComment = actionFailed(http.StatusForbidden, "forbidden", "only the person comments on a decision this way; an agent revises it with agenthail_ask")

type decisionView struct {
	ledger.ViewPin
	Title string `json:"title,omitempty"`
	Live  bool   `json:"live,omitempty"`
	URL   string `json:"url"`
}

type decisionExample struct {
	ID       string                  `json:"id"`
	Text     string                  `json:"text"`
	Expected string                  `json:"expected,omitempty"`
	Readings []ledger.ExampleReading `json:"readings,omitempty"`
	Proposed bool                    `json:"proposed,omitempty"`
}

type decisionIntent struct {
	AskID     string            `json:"askId,omitempty"`
	Words     []ledger.WordsRef `json:"words,omitempty"`
	Clauses   []string          `json:"clauses,omitempty"`
	Preserves []string          `json:"preserves,omitempty"`
	Examples  []decisionExample `json:"examples,omitempty"`
}

type decisionWork struct {
	ID           string              `json:"id"`
	Text         string              `json:"text"`
	Type         ledger.WorkType     `json:"type"`
	Sections     map[string]string   `json:"sections,omitempty"`
	Assumptions  []ledger.Assumption `json:"assumptions,omitempty"`
	ScopeMissing []string            `json:"scopeMissing,omitempty"`
}

type decisionDetail struct {
	LedgerKey      string                    `json:"ledgerKey"`
	QuestionID     string                    `json:"questionId"`
	Revision       int                       `json:"revision"`
	Current        bool                      `json:"current"`
	Decides        ledger.DecisionKind       `json:"decides"`
	Decider        ledger.Decider            `json:"decider"`
	Text           string                    `json:"text"`
	Recommendation string                    `json:"recommendation"`
	Options        []ledger.DecisionOption   `json:"options,omitempty"`
	Views          []decisionView            `json:"views,omitempty"`
	Comments       []ledger.QuestionNote     `json:"comments,omitempty"`
	Revisions      []ledger.QuestionRevision `json:"revisions,omitempty"`
	Asker          string                    `json:"asker"`
	Work           *decisionWork             `json:"work,omitempty"`
	Intent         *decisionIntent           `json:"intent,omitempty"`
}

func decisionAskTarget(ask registry.Ask) (key, questionID string, revision int, ok bool) {
	if ask.Origin != registry.AskOriginLedger {
		return "", "", 0, false
	}
	key, id, ok := registry.ParseLedgerAskRef(ask.Ref)
	if !ok {
		return "", "", 0, false
	}
	questionID, revision = registry.SplitDecisionRef(id)
	return key, questionID, revision, revision > 0
}

func (d *Daemon) decisionDetailFor(ask registry.Ask) *decisionDetail {
	key, questionID, revision, ok := decisionAskTarget(ask)
	if !ok {
		return nil
	}
	board, err := d.ledgerStore().Board(key)
	if err != nil {
		return nil
	}
	q, found := ledgerQuestion(board, questionID)
	if !found {
		return nil
	}
	detail := &decisionDetail{LedgerKey: key, QuestionID: q.ID, Revision: revision, Current: revision == q.Revision, Decides: q.Decides, Decider: q.Decider,
		Text: q.Text, Recommendation: q.Recommendation, Options: q.Options, Comments: q.Comments, Revisions: q.Revisions, Asker: d.resolveDisplay(q.OwnerSessionID)}
	shown := q.Views
	for _, r := range q.Revisions {
		if r.Revision == revision {
			detail.Text, detail.Recommendation, detail.Options, shown = r.Text, r.Recommendation, r.Options, r.Views
		}
	}
	for _, pin := range shown {
		detail.Views = append(detail.Views, d.decisionViewOf(pin))
	}
	if item, ok := board.WorkItem(q.Target); ok {
		detail.Work = &decisionWork{ID: item.ID, Text: item.Text, Type: item.Type, Sections: item.Sections, Assumptions: item.Assumptions, ScopeMissing: item.ScopeMissing}
		detail.Intent = intentOf(board, item)
	}
	return detail
}

func (d *Daemon) decisionViewOf(pin ledger.ViewPin) decisionView {
	view := decisionView{ViewPin: pin, URL: "/api/v1/session-view?" + url.Values{"sessionId": {pin.SessionID}, "name": {pin.Name}, "version": {strconv.Itoa(pin.Version)}}.Encode()}
	if meta, _, err := d.views.GetVersion(pin.SessionID, pin.Name, pin.Version); err == nil {
		view.Title, view.Live = meta.Title, meta.Live
	}
	return view
}

func intentOf(board *ledger.Board, item ledger.WorkItem) *decisionIntent {
	ctx, ok := board.WorkContext(item.ID)
	if !ok || ctx.Clause == nil {
		return nil
	}
	intent := &decisionIntent{AskID: ctx.Clause.AskID, Words: ctx.Clause.Words}
	for _, ask := range board.AllAsks() {
		if ask.ID != ctx.Clause.AskID {
			continue
		}
		for _, c := range ask.Clauses {
			if c.State == ledger.StateRejected {
				continue
			}
			switch c.Kind {
			case ledger.ClauseKindPreserve:
				intent.Preserves = append(intent.Preserves, c.Text)
			case ledger.ClauseKindExample:
				intent.Examples = append(intent.Examples, decisionExample{ID: c.ID, Text: c.Text, Expected: c.Expected, Readings: c.Readings, Proposed: c.Source == ledger.SourceProposed})
			default:
				intent.Clauses = append(intent.Clauses, c.Text)
			}
		}
	}
	return intent
}

func (d *Daemon) personQuestionWrite(ctx context.Context, request map[string]any) error {
	body, err := json.Marshal(request)
	if err != nil {
		return err
	}
	call, err := http.NewRequestWithContext(context.WithValue(ctx, personLedgerWriteKey{}, true), http.MethodPost, "/api/v1/ledger/question", bytes.NewReader(body))
	if err != nil {
		return err
	}
	recorder := newActionRecorder()
	d.ledgerWriteRoute(d.apiLedgerQuestionHandler)(recorder, call)
	reply := recorder.reply()
	if reply.Status < http.StatusMultipleChoices {
		return nil
	}
	var failure struct {
		Error struct{ Code, Message string } `json:"error"`
	}
	_ = json.Unmarshal(reply.Body, &failure)
	status, code := reply.Status, failure.Error.Code
	if status == http.StatusBadRequest {
		status, code = http.StatusConflict, "conflict"
	}
	return actionFailed(status, code, failure.Error.Message)
}

func (d *Daemon) doDecisionComment(ctx context.Context, p principal, request dashboardActionRequest) (actionResult, error) {
	if !p.forThePerson() {
		return actionResult{}, errNotThePersonsComment
	}
	ask, found, err := d.Registry.Ask(strings.TrimSpace(request.RequestID))
	if err != nil {
		return actionResult{}, actionFailed(http.StatusInternalServerError, "registry_error", err.Error())
	}
	key, questionID, revision, ok := decisionAskTarget(ask)
	if !found || !ok || ask.State != registry.AskOpen {
		return actionResult{}, staleRequest()
	}
	text := strings.TrimSpace(request.Message)
	if text == "" {
		return actionResult{}, invalidRequest("a comment needs its text")
	}
	write := map[string]any{"projectKey": key, "sessionId": ask.SessionID, "action": ledger.QuestionComment, "questionId": questionID, "revision": revision, "comment": text, "quote": strings.TrimSpace(request.Quote)}
	if request.View != nil {
		write["view"] = request.View
	}
	if err := d.personQuestionWrite(ctx, write); err != nil {
		return actionResult{}, err
	}
	d.tellLedgerOwner(ask, fmt.Sprintf("[intent ledger] The person commented on %s revision %d: %s\nRevise it with agenthail_ask revise %s, answering the comment.", ledger.ShortID(questionID), revision, text, questionID), "")
	d.publishAsk(ask.SessionID)
	return actionOK(map[string]any{"ok": true, "result": map[string]any{"requestId": ask.ID, "outcome": "commented"}}), nil
}

func (d *Daemon) dismissLedgerDecision(ctx context.Context, ask registry.Ask, note string) (bool, error) {
	key, questionID, revision, ok := decisionAskTarget(ask)
	if !ok {
		return false, nil
	}
	reason := strings.TrimSpace(note)
	if reason == "" {
		return true, invalidRequest("dismissing a decision needs the reason; its asker is told it")
	}
	if err := d.personQuestionWrite(ctx, map[string]any{"projectKey": key, "sessionId": ask.SessionID, "action": ledger.QuestionDismiss, "questionId": questionID, "revision": revision, "reason": reason}); err != nil {
		return true, err
	}
	d.wakeLedgerAsks(key)
	d.tellLedgerOwner(ask, fmt.Sprintf("[intent ledger] The person dismissed %s: %s", ledger.ShortID(questionID), reason), "ledger-decision-dismissed:"+ask.ID)
	return true, nil
}
