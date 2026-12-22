package daemon

import (
	"encoding/json"
	"net/http"
	"net/url"
	"slices"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/testkit"
)

type sentSecrets struct {
	Requests []struct {
		Questions []struct {
			Secret *bool `json:"secret"`
		} `json:"questions"`
		Ask *struct {
			Questions []struct {
				Secret *bool `json:"secret"`
			} `json:"questions"`
		} `json:"ask"`
	} `json:"requests"`
}

func secretMark(secret *bool) string {
	switch {
	case secret == nil:
		return "unsaid"
	case *secret:
		return "secret"
	}
	return "open"
}

func (s sentSecrets) marks() (questions, ask []string) {
	for _, request := range s.Requests {
		for _, question := range request.Questions {
			questions = append(questions, secretMark(question.Secret))
		}
		if request.Ask != nil {
			for _, question := range request.Ask.Questions {
				ask = append(ask, secretMark(question.Secret))
			}
		}
	}
	return questions, ask
}

func (h *runningDaemon) decisionSecrets(sessionID string) sentSecrets {
	_, payload := h.request(http.MethodGet, "/api/v1/decisions", nil)
	var page struct {
		Decisions []struct {
			SessionID string `json:"sessionId"`
			sentSecrets
		} `json:"decisions"`
	}
	if json.Unmarshal(payload, &page) != nil {
		return sentSecrets{}
	}
	for _, item := range page.Decisions {
		if item.SessionID == sessionID {
			return item.sentSecrets
		}
	}
	return sentSecrets{}
}

func (h *runningDaemon) requestSecrets(t *testing.T, sessionID string) sentSecrets {
	t.Helper()
	status, payload := h.request(http.MethodGet, "/api/v1/requests?sessionId="+url.QueryEscape(sessionID), nil)
	var listed sentSecrets
	if err := json.Unmarshal(payload, &listed); status != http.StatusOK || err != nil {
		t.Fatalf("requests status=%d body=%s err=%v", status, payload, err)
	}
	return listed
}

func TestAQuestionCodexMarksSecretIsMarkedInTheInboxAndTheSessionsRequests(t *testing.T) {
	q := newCodexQuestionHarness(t)
	id := q.create(t, "Deploy the service")
	codex := q.lifecycle.Daemon()
	codex.OpenRequest(9, "item/tool/requestUserInput", map[string]any{
		"threadId": id, "turnId": "turn-1", "itemId": "call_q", "startedAtMs": float64(time.Now().UnixMilli()),
		"questions": []any{
			map[string]any{"id": "token", "question": "What is the deploy token?", "header": "Token", "isOther": true, "isSecret": true, "options": nil},
			map[string]any{"id": "region", "question": "Which region?", "header": "Region", "isOther": true, "isSecret": false, "options": []any{map[string]any{"label": "East"}, map[string]any{"label": "West"}}},
		},
	})
	codex.Notify("thread/status/changed", map[string]any{"threadId": id, "status": map[string]any{"type": "active", "activeFlags": []any{"waitingOnUserInput"}}})

	want := []string{"secret", "open"}
	testkit.Eventually(t, "the inbox to mark the secret question and not the other", 10*time.Second, func() bool {
		got, _ := q.h.decisionSecrets(id).marks()
		return slices.Equal(got, want)
	})
	if got, _ := q.h.requestSecrets(t, id).marks(); !slices.Equal(got, want) {
		t.Fatalf("the session's requests mark %v, want %v", got, want)
	}
}

func TestAStoredCodexQuestionKeepsWhetherItIsSecret(t *testing.T) {
	q := newCodexQuestionHarness(t)
	id := q.create(t, "Plan the service")
	item := twoQuestionItem("call_two")
	item["questions"].([]any)[1].(map[string]any)["isSecret"] = true
	q.items.set(id, inTurn("turn-1", item))
	q.lifecycle.Daemon().CompleteTurn(id, twoQuestionDatabase)

	askID := q.h.awaitQuestionDecision(t, id).Requests[0].ID
	want := []string{"open", "secret"}
	stored, found, err := q.store.Ask(askID)
	if err != nil || !found {
		t.Fatalf("found=%v err=%v", found, err)
	}
	var kept []string
	for _, question := range stored.Questions {
		kept = append(kept, secretMark(question.Secret))
	}
	if !slices.Equal(kept, want) {
		t.Fatalf("the stored question marks %v, want %v", kept, want)
	}
	for where, sent := range map[string]sentSecrets{"inbox": q.h.decisionSecrets(id), "session's requests": q.h.requestSecrets(t, id)} {
		if questions, ask := sent.marks(); !slices.Equal(questions, want) || !slices.Equal(ask, want) {
			t.Fatalf("the %s marks questions %v and the ask's %v, want %v", where, questions, ask, want)
		}
	}
}

func TestAPairedHostPassesOnWhetherAQuestionIsSecretToTheLeadAndThePerson(t *testing.T) {
	l := leadOnTheOtherHost(t)
	yes, no := true, false
	l.laptop.fake.mu.Lock()
	l.laptop.fake.open = map[string][]surface.Request{l.worker: {{ID: "call_q", Kind: surface.WaitingQuestion, Tool: "request_user_input", Questions: []surface.Question{
		{Question: "What is the deploy token?", Secret: &yes},
		{Question: "Which region?", Secret: &no},
		{Question: "Which branch?"},
	}}}}
	l.laptop.fake.mu.Unlock()
	worker, err := l.laptop.reg.Session(l.worker)
	if err != nil {
		t.Fatal(err)
	}
	l.laptop.daemon.syncWaits(*worker, &surface.Waiting{Kind: surface.WaitingQuestion, ID: "call_q", Answerable: true})
	l.laptop.daemon.background.wait()
	asks, err := l.laptop.reg.OpenPermissionAsks(l.worker)
	if err != nil || len(asks) != 1 || asks[0].RoutedTo != "vps-a" {
		t.Fatalf("asks=%+v err=%v, want one held by the lead on the paired host", asks, err)
	}

	shown := func(who string) {
		t.Helper()
		open, err := l.vps.daemon.hostOpenRequests(t.Context(), l.workerQ, "vps-a")
		if err != nil || len(open.requests) != 1 {
			t.Fatalf("%s: requests=%+v err=%v", who, open.requests, err)
		}
		var got []string
		for _, question := range open.requests[0].Questions {
			got = append(got, secretMark(question.Secret))
		}
		if want := []string{"secret", "open", "unsaid"}; !slices.Equal(got, want) {
			t.Fatalf("%s: the paired host reads %v, want %v", who, got, want)
		}
	}
	shown("while the lead holds it")
	if passed := l.laptop.daemon.escalateAsk(asks[0], "", registry.AskPassedOn); passed.RoutedTo != registry.AskToPerson {
		t.Fatalf("passed on to %q, want the person", passed.RoutedTo)
	}
	shown("once passed on to the person")
}
