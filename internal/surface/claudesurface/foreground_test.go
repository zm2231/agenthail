package claudesurface

import (
	"context"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/zm2231/agenthail/internal/claudehost"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/claudesurface/claudetest"
	"github.com/zm2231/agenthail/internal/testkit"
)

// agentTurn is a terminal turn that starts a background agent and ends,
// written as Claude 2.1.325 writes it; ended adds the turn_duration record
// Claude writes as the turn ends.
func agentTurn(at time.Time, ended bool) []any {
	stamp := at.Format(time.RFC3339Nano)
	lines := []any{
		map[string]any{"type": "user", "uuid": "prompt", "timestamp": stamp, "message": map[string]any{"role": "user", "content": "Catch me up"}},
		backgroundCall(at, "call-agent", "Agent", map[string]any{"description": "Read the transcripts", "run_in_background": true}),
		backgroundResult(at, "call-agent", map[string]any{"isAsync": true, "agentId": "a-catchup"}),
		map[string]any{"type": "assistant", "uuid": "reply", "timestamp": stamp, "message": map[string]any{"id": "m1", "role": "assistant", "stop_reason": "end_turn", "content": []any{map[string]any{"type": "text", "text": "Started."}}}},
	}
	if ended {
		lines = append(lines, map[string]any{"type": "system", "subtype": "turn_duration", "timestamp": stamp})
	}
	return lines
}

func terminalAgentSession(t *testing.T, status, waitingFor string, lines ...any) (*Claude, *surface.Session) {
	t.Helper()
	fixture := claudetest.New(t)
	fixture.RecordStatus("conversation-test", fixture.Home, "", status, waitingFor, time.Now().Add(-time.Minute))
	return NewClaude(nil, fixture.Home), &surface.Session{ID: "conversation-test", Surface: surface.KindClaude, PID: fixture.PID, Status: surface.StatusBusy, Transcript: backgroundTranscript(t, lines...), HasLocal: true}
}

func TestATerminalSessionWhoseTurnEndedIsIdleWhileItsBackgroundAgentRuns(t *testing.T) {
	c, sess := terminalAgentSession(t, "busy", "", agentTurn(time.Now().UTC().Add(time.Second), true)...)
	observation, err := c.Observe(context.Background(), sess)
	if err != nil {
		t.Fatal(err)
	}
	if observation.Status != surface.StatusIdle || observation.ActiveTurnID != "" || observation.Activity != nil {
		t.Fatalf("status=%s turn=%q activity=%+v; a turn that ended takes messages", observation.Status, observation.ActiveTurnID, observation.Activity)
	}
	if background := observation.BackgroundTasks; !surface.BackgroundRunning(background) || len(background.Tasks) != 1 || background.Tasks[0].ID != "a-catchup" {
		t.Fatalf("background = %+v; the agent still runs, as its own fact", background)
	}
	local, err := c.LocalStatus(context.Background(), *sess)
	if err != nil || local.Status != surface.StatusIdle {
		t.Fatalf("local status=%s err=%v", local.Status, err)
	}
}

func TestATerminalTurnStillEndingIsBusy(t *testing.T) {
	c, sess := terminalAgentSession(t, "busy", "", agentTurn(time.Now().UTC().Add(time.Second), false)...)
	observation, err := c.Observe(context.Background(), sess)
	if err != nil || observation.Status != surface.StatusBusy {
		t.Fatalf("observation=%+v err=%v; Claude has written the reply but not ended the turn", observation, err)
	}
}

func TestABackgroundAgentsPromptAfterTheTurnEndedHoldsNoMessage(t *testing.T) {
	c, sess := terminalAgentSession(t, "waiting", "approve Bash", agentTurn(time.Now().UTC().Add(time.Second), true)...)
	observation, err := c.Observe(context.Background(), sess)
	if err != nil {
		t.Fatal(err)
	}
	if observation.Status != surface.StatusIdle || observation.WaitingOn == nil || !observation.WaitingOn.Background || observation.WaitingOn.HoldsTurn() {
		t.Fatalf("status=%s waiting=%+v; the prompt is the background agent's, listed for the person but holding no turn", observation.Status, observation.WaitingOn)
	}

	at := time.Now().UTC().Add(time.Second)
	c, sess = terminalAgentSession(t, "waiting", "approve Bash",
		map[string]any{"type": "user", "uuid": "prompt", "timestamp": at.Format(time.RFC3339Nano), "message": map[string]any{"role": "user", "content": "Deploy"}},
		backgroundCall(at, "call-bash", "Bash", map[string]any{"command": "make deploy"}),
	)
	observation, err = c.Observe(context.Background(), sess)
	if err != nil || observation.Status != surface.StatusBusy || !observation.WaitingOn.HoldsTurn() {
		t.Fatalf("observation=%+v err=%v; a prompt in the running turn holds it", observation, err)
	}
}

func TestAHostSessionWhoseTurnEndedIsIdleWhileItsBackgroundAgentRunsOrAsks(t *testing.T) {
	c, fixture := hostedClaude(t)
	client := fixture.Start(t)
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()
	for _, text := range []string{"AGENT 30000", "AGENT ASK 30000"} {
		id := uuid.NewString()
		fixture.Open(t, client, id)
		if _, err := client.Send(ctx, claudehost.SendRequest{SessionID: id, UUID: uuid.NewString(), Text: text}); err != nil {
			t.Fatal(err)
		}
		var observation *surface.TurnObservation
		testkit.Eventually(t, text+": the turn to end while the agent runs", 15*time.Second, func() bool {
			sess := listedSession(t, c, id)
			var err error
			if observation, err = c.Observe(ctx, sess); err != nil {
				t.Fatal(err)
			}
			return observation.CompletedTurnID != "" && surface.BackgroundRunning(observation.BackgroundTasks) && (text == "AGENT 30000" || observation.WaitingOn != nil)
		})
		if observation.Status != surface.StatusIdle || observation.ActiveTurnID != "" {
			t.Fatalf("%s: status=%s turn=%q; the agent runs on its own", text, observation.Status, observation.ActiveTurnID)
		}
		if observation.WaitingOn.HoldsTurn() {
			t.Fatalf("%s: waiting=%+v holds the session", text, observation.WaitingOn)
		}
	}
}

func TestATerminalDialogHoldsTheSessionAfterItsTurnEnded(t *testing.T) {
	c, sess := terminalAgentSession(t, "waiting", "dialog open", agentTurn(time.Now().UTC().Add(time.Second), true)...)
	observation, err := c.Observe(context.Background(), sess)
	if err != nil || observation.Status != surface.StatusBusy || !observation.WaitingOn.HoldsTurn() || observation.WaitingOn.Kind != surface.WaitingDialog {
		t.Fatalf("observation=%+v err=%v; only the terminal settles its dialog", observation, err)
	}
}

func TestAPeerMessageATerminalSessionHeldIsObservedWithItsSender(t *testing.T) {
	at := time.Now().UTC().Add(time.Second)
	held := map[string]any{"type": "system", "subtype": "informational", "level": "warning", "timestamp": at.Format(time.RFC3339Nano),
		"content": "Held peer message — from uds:/tmp/cc-socks/1611393.sock [verified pid 1610082] (peer claims name: agenthail/claude: @worker); preview: «done» — not delivered to Claude (1 held). The sending session's permission mode class doesn't match this session's. Review it below, or set \"crossSessionInbound\" to \"accept\"."}
	other := map[string]any{"type": "system", "subtype": "informational", "timestamp": at.Format(time.RFC3339Nano), "content": "Something else Claude said"}
	c, sess := terminalAgentSession(t, "waiting", "permission prompt", append(agentTurn(at, true), held, other)...)
	observation, err := c.Observe(context.Background(), sess)
	if err != nil {
		t.Fatal(err)
	}
	if len(observation.PeerHolds) != 1 || observation.PeerHolds[0].From != "uds:/tmp/cc-socks/1611393.sock" || !observation.PeerHolds[0].At.Equal(at) {
		t.Fatalf("peer holds = %+v, want the one Claude held, by the address it came from and when", observation.PeerHolds)
	}
}
