package cli

import (
	"context"
	"encoding/json"
	"net"
	"net/http"
	"net/url"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/dashconfig"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/registry/registrytest"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/claudesurface"
	"github.com/zm2231/agenthail/internal/surface/claudesurface/claudetest"
)

const restartConversation = "conversation-question"

type promptRestart struct {
	t      *testing.T
	claude *claudetest.Fixture
	store  *registry.Registry
	listen string
	// held is the dashboard's port, bound until the first daemon takes it.
	held    net.Listener
	client  *daemonAPIClient
	decided chan *claudesurface.ClaudePromptDecision
}

func newPromptRestart(t *testing.T) (*promptRestart, func()) {
	t.Helper()
	previousRetry, previousHeld := claudePromptHookRetry, claudePromptHookHeld
	claudePromptHookRetry, claudePromptHookHeld = 20*time.Millisecond, time.Hour
	t.Cleanup(func() { claudePromptHookRetry, claudePromptHookHeld = previousRetry, previousHeld })
	t.Setenv("HOME", t.TempDir())
	claude := claudetest.New(t)
	claude.Listen()
	transcript := claude.Transcript(restartConversation, claude.Home)
	claude.RecordStatus(restartConversation, claude.Home, "session_question", "waiting", "input needed", time.Now())
	store, err := registry.Open(registrytest.Path(t))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { store.Close() })
	if err := store.RecordObservedSession(surface.Session{ID: restartConversation, Bridge: "session_question", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, PID: claude.PID, Status: surface.StatusBusy, HasLocal: true, Transcript: transcript}); err != nil {
		t.Fatal(err)
	}
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	h := &promptRestart{t: t, claude: claude, store: store, listen: listener.Addr().String(), held: listener, decided: make(chan *claudesurface.ClaudePromptDecision, 1)}
	if err := dashconfig.Save(dashconfig.Config{Enabled: true, Listen: h.listen}); err != nil {
		t.Fatal(err)
	}
	stop := h.serve()
	if h.client, err = newDaemonAPIClient(); err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithCancel(context.Background())
	t.Cleanup(cancel)
	prompt := `{"session_id":"` + restartConversation + `","tool_name":"AskUserQuestion","tool_input":{"questions":[{"question":"Which branch?","header":"Branch","options":[{"label":"main","description":""},{"label":"next","description":""}],"multiSelect":false}]}}`
	go func() {
		h.decided <- holdClaudePrompt(ctx, h.client, strings.NewReader(prompt), claude.PID, func() bool { return true })
	}()
	return h, stop
}

// serve starts a daemon on the dashboard's port: the held one first, then the
// same port bound again, as a restarted daemon binds it.
func (h *promptRestart) serve() func() {
	h.t.Helper()
	listener := h.held
	h.held = nil
	if listener == nil {
		var err error
		if listener, err = net.Listen("tcp", h.listen); err != nil {
			h.t.Fatalf("the restarted daemon cannot bind its port again: %v", err)
		}
	}
	return serveTestDaemon(h.t, h.store, []surface.Surface{claudesurface.NewClaude(nil, h.claude.Home)}, listener)
}

func (h *promptRestart) heldRequest() string {
	h.t.Helper()
	for deadline := time.Now().Add(10 * time.Second); time.Now().Before(deadline); time.Sleep(20 * time.Millisecond) {
		body, status, err := h.client.call(context.Background(), http.MethodGet, "/api/v1/requests", url.Values{"sessionId": {restartConversation}}, nil, nil)
		var state surface.RequestState
		if err != nil || status != http.StatusOK || json.Unmarshal(body, &state) != nil {
			continue
		}
		for _, request := range state.Requests {
			if ask, found, err := h.store.Ask(request.ID); err == nil && found && strings.Contains(ask.Ref, ":held:") {
				return request.ID
			}
		}
	}
	h.t.Fatal("the daemon never held the prompt")
	return ""
}

func (h *promptRestart) stillHeld() {
	h.t.Helper()
	select {
	case decision := <-h.decided:
		h.t.Fatalf("the hook ended with %+v when the daemon holding its prompt stopped", decision)
	case <-time.After(200 * time.Millisecond):
	}
}

func (h *promptRestart) decision() *claudesurface.ClaudePromptDecision {
	h.t.Helper()
	select {
	case decision := <-h.decided:
		return decision
	case <-time.After(10 * time.Second):
		h.t.Fatal("the hook never ended")
		return nil
	}
}

func TestAPromptHeldAcrossADaemonRestartIsAnsweredThroughTheNewDaemon(t *testing.T) {
	h, stop := newPromptRestart(t)
	h.heldRequest()
	stop()
	h.stillHeld()

	t.Cleanup(h.serve())
	action := map[string]any{"action": "respond", "sessionId": restartConversation, "requestId": h.heldRequest(), "decision": map[string]any{"answers": map[string]string{"Which branch?": "next"}}}
	if body, status, err := h.client.call(context.Background(), http.MethodPost, "/api/v1/actions", nil, action, nil); err != nil || status != http.StatusOK {
		t.Fatalf("respond status=%d err=%v body=%s", status, err, body)
	}
	decision := h.decision()
	if decision == nil || decision.Behavior != "allow" {
		t.Fatalf("decision=%+v", decision)
	}
	if answers, _ := decision.UpdatedInput["answers"].(map[string]any); answers["Which branch?"] != "next" {
		t.Fatalf("updatedInput=%+v", decision.UpdatedInput)
	}
}

func TestAPromptSettledWhileNoDaemonHeldItIsNotShownForTheSessionsNextPrompt(t *testing.T) {
	h, stop := newPromptRestart(t)
	h.heldRequest()
	stop()
	h.stillHeld()
	h.claude.RecordStatus(restartConversation, h.claude.Home, "session_question", "waiting", "approve Bash", time.Now().Add(5*time.Second))

	t.Cleanup(h.serve())
	if decision := h.decision(); decision != nil {
		t.Fatalf("a settled prompt got decision %+v", decision)
	}
	body, status, err := h.client.call(context.Background(), http.MethodGet, "/api/v1/requests", url.Values{"sessionId": {restartConversation}}, nil, nil)
	if (err != nil && status != http.StatusBadRequest) || strings.Contains(string(body), "Which branch?") {
		t.Fatalf("requests status=%d err=%v body=%s", status, err, body)
	}
}

func TestAPromptAnsweredInTheTerminalWhileNoDaemonHeldItIsNotShownByTheNextDaemon(t *testing.T) {
	h, stop := newPromptRestart(t)
	h.heldRequest()
	stop()
	h.stillHeld()
	h.claude.RecordStatus(restartConversation, h.claude.Home, "session_question", "busy", "", time.Now().Add(time.Second))

	t.Cleanup(h.serve())
	for deadline := time.Now().Add(10 * time.Second); ; time.Sleep(20 * time.Millisecond) {
		select {
		case decision := <-h.decided:
			if decision != nil {
				t.Fatalf("a prompt answered in the terminal got decision %+v", decision)
			}
			if waiting, err := h.store.SessionWaiting(restartConversation); err != nil || waiting != nil {
				t.Fatalf("the session still waits on %+v err=%v", waiting, err)
			}
			return
		default:
		}
		if time.Now().After(deadline) {
			t.Fatal("the hook never ended")
		}
		body, status, err := h.client.call(context.Background(), http.MethodGet, "/api/v1/requests", url.Values{"sessionId": {restartConversation}}, nil, nil)
		if err == nil && status == http.StatusOK && strings.Contains(string(body), "Which branch?") {
			t.Fatalf("the next daemon showed a prompt answered in the terminal: %s", body)
		}
	}
}
