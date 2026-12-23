package daemon

import (
	"bytes"
	"context"
	"encoding/json"
	"log"
	"net/http"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/codexsurface"
	"github.com/zm2231/agenthail/internal/testkit"
)

func (s *secretHarness) askApproval(t *testing.T, threadID string) string {
	t.Helper()
	s.lifecycle.Daemon().OpenRequest(9, "item/commandExecution/requestApproval", map[string]any{
		"threadId": threadID, "turnId": "turn-1", "itemId": "call_1", "command": "make deploy", "cwd": "/work",
		"startedAtMs": float64(time.Now().UnixMilli()), "availableDecisions": []any{"accept", "decline"},
	})
	s.lifecycle.Daemon().SetActiveFlags(threadID, "waitingOnApproval")
	return s.awaitOpenAsk(t, threadID).ID
}

func TestAnAnswerAStoppedDaemonDidNotDeliverIsAskedForAgainOnlyWhileTheProviderHoldsTheRequest(t *testing.T) {
	region := []any{map[string]any{"id": "region", "question": regionQuestion, "header": "Region", "isOther": true, "isSecret": false, "options": nil}}
	token := []any{map[string]any{"id": "token", "question": tokenQuestion, "header": "Token", "isOther": true, "isSecret": true, "options": nil}}
	kinds := map[string]struct {
		ask    func(*secretHarness, *testing.T, string) string
		answer map[string]any
	}{
		"approval":        {(*secretHarness).askApproval, map[string]any{"choices": []string{"allow"}}},
		"question":        {func(s *secretHarness, t *testing.T, id string) string { return s.askCodex(t, id, region) }, map[string]any{"answers": map[string]string{regionQuestion: "East"}}},
		"secret question": {func(s *secretHarness, t *testing.T, id string) string { return s.askCodex(t, id, token) }, map[string]any{"answers": map[string]string{tokenQuestion: fakeSecret}}},
	}
	interrupted := func(t *testing.T, kind string) (*secretHarness, string, string) {
		s := newSecretHarness(t)
		id := s.create(t, "Deploy the service")
		askID := kinds[kind].ask(s, t, id)
		testkit.Eventually(t, "the person to be told", 15*time.Second, func() bool {
			ask, _, _ := s.store.Ask(askID)
			return !ask.AnnouncedAt.IsZero()
		})
		s.stop()
		if claimed, err := s.store.ClaimAsk(askID, registry.AskAnswer{}, registry.AskToPerson, "dashboard", time.Now()); err != nil || !claimed {
			ask, _, _ := s.store.Ask(askID)
			t.Fatalf("claimed=%v err=%v ask=%+v", claimed, err, ask)
		}
		time.Sleep(5 * time.Millisecond)
		return s, id, askID
	}
	for kind, asked := range kinds {
		t.Run(kind+" still held", func(t *testing.T) {
			s, id, askID := interrupted(t, kind)
			s.start(t)
			testkit.Eventually(t, "the person to be told again", 15*time.Second, func() bool {
				s.h.request(http.MethodGet, "/api/v1/decisions", nil)
				return len(s.desktop.list()) > 0
			})
			if told := s.desktop.list(); len(told) != 1 || told[0].requestID != askID || !strings.Contains(told[0].message, "restarted before the last answer was delivered") {
				t.Fatalf("told %+v", told)
			}
			if status, body := s.h.keyed(t, "again", map[string]any{"action": "respond", "sessionId": id, "requestId": askID, "decision": asked.answer}); status != http.StatusOK {
				t.Fatalf("respond status=%d body=%s", status, body)
			}
			if s.codexAnswer(9) == "" {
				t.Fatal("the second answer did not reach Codex")
			}
		})
		t.Run(kind+" no longer held", func(t *testing.T) {
			s, _, askID := interrupted(t, kind)
			s.lifecycle.Daemon().Answer(9)
			s.start(t)
			testkit.Eventually(t, "the ask to close", 15*time.Second, func() bool {
				s.h.request(http.MethodGet, "/api/v1/decisions", nil)
				ask, _, _ := s.store.Ask(askID)
				return ask.State == registry.AskWithdrawn
			})
			time.Sleep(300 * time.Millisecond)
			if told := s.desktop.list(); len(told) != 0 {
				t.Fatalf("told %+v about a request that is gone", told)
			}
		})
	}
}

func TestALeadIsToldAgainOfAnApprovalItsAnswerNeverReached(t *testing.T) {
	s := newSecretHarness(t)
	lead := s.create(t, "Lead the work")
	s.lifecycle.Daemon().CompleteTurn(lead, "Ready.")
	id := s.createBy(t, lead, "Deploy the service")
	askID := s.askApproval(t, id)
	told := func(text string) bool {
		return slices.ContainsFunc(append(s.inputs("turn/start", lead), s.inputs("turn/steer", lead)...), func(got string) bool {
			return strings.Contains(got, askID) && strings.Contains(got, text)
		})
	}
	testkit.Eventually(t, "the lead to be told", 15*time.Second, func() bool { return told("is blocked on a prompt") })
	s.lifecycle.Daemon().CompleteTurn(lead, "Allowed.")
	s.stop()
	if claimed, err := s.store.ClaimAsk(askID, registry.AskAnswer{}, lead, "session "+lead, time.Now()); err != nil || !claimed {
		t.Fatalf("claimed=%v err=%v", claimed, err)
	}
	time.Sleep(5 * time.Millisecond)
	s.start(t)
	testkit.Eventually(t, "the lead to be told again", 15*time.Second, func() bool {
		s.h.request(http.MethodGet, "/api/v1/decisions", nil)
		return told("restarted before the last answer was delivered")
	})
}

type stuckCodex struct {
	*codexsurface.Codex
	responding chan struct{}
	delivers   bool
}

func (c stuckCodex) Respond(ctx context.Context, session *surface.Session, requestID string, decision surface.Decision) (string, error) {
	if c.delivers {
		if _, err := c.Codex.Respond(ctx, session, requestID, decision); err != nil {
			return "", err
		}
	}
	close(c.responding)
	<-ctx.Done()
	return "", ctx.Err()
}

func (s *secretHarness) startStoppable(t *testing.T, adapter surface.Surface) (*stoppableDaemon, func(askID, sessionID string) int) {
	t.Helper()
	d := newTestDaemon(t, s.store, []surface.Surface{adapter})
	d.pollInterval = 10 * time.Millisecond
	d.log = log.New(s.log, "", 0)
	recordDesktop(d)
	running := runStoppable(t, d)
	return running, func(askID, sessionID string) int {
		body, _ := json.Marshal(map[string]any{"action": "respond", "sessionId": sessionID, "requestId": askID, "decision": map[string]any{"choices": []string{"allow"}}})
		request, _ := http.NewRequest(http.MethodPost, running.server.URL+"/api/v1/actions", bytes.NewReader(body))
		request.Header.Set("Authorization", "Bearer "+dashboardTestToken)
		request.Header.Set("Content-Type", "application/json")
		response, err := http.DefaultClient.Do(request)
		if err != nil {
			return 0
		}
		defer response.Body.Close()
		return response.StatusCode
	}
}

func TestAnAnswerAcceptedWhileTheDaemonStopsIsDeliveredOrAskedForAgain(t *testing.T) {
	asked := func(t *testing.T) (*secretHarness, string, string) {
		s := newSecretHarness(t)
		id := s.create(t, "Deploy the service")
		askID := s.askApproval(t, id)
		testkit.Eventually(t, "the person to be told", 15*time.Second, func() bool {
			ask, _, _ := s.store.Ask(askID)
			return !ask.AnnouncedAt.IsZero()
		})
		s.stop()
		return s, id, askID
	}
	t.Run("delivered", func(t *testing.T) {
		s, id, askID := asked(t)
		running, answer := s.startStoppable(t, codexsurface.NewCodex(unreachableDesktop))
		status := 0
		running.atClose = func() { status = answer(askID, id) }
		running.signal()
		running.awaitStop(t)
		ask, _, err := s.store.Ask(askID)
		if err != nil || status != http.StatusOK || ask.State != registry.AskAnswered || ask.AppliedAt.IsZero() || !strings.Contains(s.codexAnswer(9), "accept") {
			t.Fatalf("status=%d ask=%+v err=%v Codex got %q", status, ask, err, s.codexAnswer(9))
		}
	})
	t.Run("cut", func(t *testing.T) {
		s, id, askID := asked(t)
		stuck := stuckCodex{codexsurface.NewCodex(unreachableDesktop), make(chan struct{}), false}
		running, answer := s.startStoppable(t, stuck)
		go answer(askID, id)
		<-stuck.responding
		running.signal()
		running.awaitStop(t)
		if s.codexAnswer(9) != "" {
			t.Fatal("the cut answer reached Codex")
		}
		time.Sleep(5 * time.Millisecond)
		s.start(t)
		testkit.Eventually(t, "the person to be told again", 15*time.Second, func() bool {
			s.h.request(http.MethodGet, "/api/v1/decisions", nil)
			return slices.ContainsFunc(s.desktop.list(), func(told requestPush) bool {
				return told.requestID == askID && strings.Contains(told.message, "restarted before the last answer was delivered")
			})
		})
	})
	t.Run("cut after Codex took it", func(t *testing.T) {
		s, id, askID := asked(t)
		stuck := stuckCodex{codexsurface.NewCodex(unreachableDesktop), make(chan struct{}), true}
		running, answer := s.startStoppable(t, stuck)
		go answer(askID, id)
		<-stuck.responding
		running.signal()
		running.awaitStop(t)
		time.Sleep(5 * time.Millisecond)
		s.start(t)
		testkit.Eventually(t, "the ask to close", 15*time.Second, func() bool {
			s.h.request(http.MethodGet, "/api/v1/decisions", nil)
			ask, _, _ := s.store.Ask(askID)
			return ask.State == registry.AskWithdrawn
		})
		time.Sleep(300 * time.Millisecond)
		if told := s.desktop.list(); len(told) != 0 {
			t.Fatalf("told %+v about an answer Codex took", told)
		}
		if n := len(s.lifecycle.Daemon().Responses()); n != 1 {
			t.Fatalf("Codex was answered %d times", n)
		}
	})
}
