package daemon

import (
	"context"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/modelcontextprotocol/go-sdk/mcp"

	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/testkit"
	"github.com/zm2231/agenthail/internal/voice"
)

func TestTheOperatorCannotWorkADelegatedTurnWhileItsCallIsWithASession(t *testing.T) {
	d, r, fake, _, to := daemonFixture(t)
	other := surface.Session{ID: "other", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Name: "Other session", Transport: "desktop", Status: surface.StatusIdle}
	operatorSession := surface.Session{ID: "operator", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Name: "Voice operator", Transport: "desktop", Status: surface.StatusIdle}
	for _, session := range []surface.Session{to, other, operatorSession} {
		fake.sessions[session.ID] = session
		if err := r.RecordObservedSession(session); err != nil {
			t.Fatal(err)
		}
	}
	call := &toolVoice{answers: map[string]toolAnswer{}}
	service := voice.NewWithTargetsAndOperatorSourceAndStream(filepath.Join(t.TempDir(), "voice", "operator.json"), call, d.registerVoiceOperator, d.resolveVoiceTarget, d.dispatcher(), nil, daemonVoiceStreamProvider{daemon: d})
	t.Cleanup(service.Close)
	apply := func(action voice.Action) {
		t.Helper()
		if _, err := service.Apply(context.Background(), "phone", action); err != nil {
			t.Fatalf("%s: %v", action.Action, err)
		}
	}
	operator := asOperator(t, d, mcpServer(t, d), "operator")
	d.voice.Swap(service).Close()
	refusedIn := func(tool string, turn map[string]any) string {
		t.Helper()
		params := callParams(tool, nil)
		if turn != nil {
			params.Meta = mcp.Meta{"x-codex-turn-metadata": turn}
		}
		result, err := operator.CallTool(t.Context(), params)
		if err != nil {
			t.Fatalf("%s: %v", tool, err)
		}
		if !result.IsError {
			return ""
		}
		out, _ := result.StructuredContent.(map[string]any)
		message, _ := out["message"].(string)
		return message
	}
	delegated := map[string]any{"turn_id": "turn-delegated", "turn_trigger": "realtime"}
	persons := map[string]any{"turn_id": "turn-person"}

	apply(voice.Action{Action: "prepare"})
	apply(voice.Action{Action: "select", TargetID: to.ID})
	if message := refusedIn("agenthail_sessions", delegated); message != "" {
		t.Fatalf("a call not yet started refused the operator: %s", message)
	}
	apply(voice.Action{Action: "start", AttemptID: "call-a", SDP: "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\n"})
	testkit.Eventually(t, "the call to negotiate", 10*time.Second, func() bool { return service.View("phone").SDP != "" })
	apply(voice.Action{Action: "connected", AttemptID: "call-a"})

	if message := refusedIn("agenthail_sessions", delegated); !strings.Contains(message, voice.BoundRefusalLine) {
		t.Fatalf("the operator worked a delegated turn during a session-bound call: %q", message)
	}
	if message := refusedIn("agenthail_whoami", delegated); message != "" {
		t.Fatalf("the operator could not see who it is: %s", message)
	}
	if message := refusedIn("agenthail_sessions", persons); message != "" {
		t.Fatalf("a turn no delegation started was refused: %s", message)
	}
	if message := refusedIn("agenthail_sessions", nil); message != "" {
		t.Fatalf("a call without turn metadata was refused: %s", message)
	}

	if moved := call.call(t, "voice_transfer", map[string]any{"targetId": other.ID}); !moved.success {
		t.Fatalf("voice_transfer on a session-bound call: %+v", moved)
	}
	if target := service.View("phone").Target; target == nil || target.ID != other.ID {
		t.Fatalf("the call did not move to the other session: %+v", target)
	}
	if returned := call.call(t, "voice_return_to_orchestrator", map[string]any{}); !returned.success {
		t.Fatalf("voice_return_to_orchestrator on a session-bound call: %+v", returned)
	}
	if target := service.View("phone").Target; target != nil {
		t.Fatalf("the call did not return to the orchestrator: %+v", target)
	}
	if message := refusedIn("agenthail_sessions", delegated); message != "" {
		t.Fatalf("the orchestrator call refused a delegated turn: %s", message)
	}
}
