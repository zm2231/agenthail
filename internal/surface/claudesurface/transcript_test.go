package claudesurface

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/codexsurface"
	"github.com/zm2231/agenthail/internal/surface/surfacetest"
	"github.com/zm2231/agenthail/internal/testkit"
)

func writeTranscript(t *testing.T, content string) string {
	t.Helper()
	path := filepath.Join(t.TempDir(), "session.jsonl")
	if err := os.WriteFile(path, []byte(strings.TrimSpace(content)+"\n"), 0600); err != nil {
		t.Fatal(err)
	}
	return path
}

func TestClaudeListOmitsDeadBridgeProcesses(t *testing.T) {
	home := t.TempDir()
	dir := filepath.Join(home, ".claude", "sessions")
	if err := os.MkdirAll(dir, 0700); err != nil {
		t.Fatal(err)
	}
	active := `{"sessionId":"active","bridgeSessionId":"session_active","pid":` + fmt.Sprint(os.Getpid()) + `,"status":"idle"}`
	stale := `{"sessionId":"stale","bridgeSessionId":"session_stale","pid":2147483647,"status":"idle"}`
	if err := os.WriteFile(filepath.Join(dir, "active.json"), []byte(active), 0600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "stale.json"), []byte(stale), 0600); err != nil {
		t.Fatal(err)
	}
	sessions, err := NewClaude(nil, home).List(context.Background())
	if err != nil || len(sessions) != 1 || sessions[0].ID != "active" {
		t.Fatalf("sessions=%+v err=%v", sessions, err)
	}
}

func TestClaudeListUsesTranscriptTurnState(t *testing.T) {
	home := t.TempDir()
	cwd := t.TempDir()
	sessionsDir := filepath.Join(home, ".claude", "sessions")
	if err := os.MkdirAll(sessionsDir, 0700); err != nil {
		t.Fatal(err)
	}
	bridge := `{"bridgeSessionId":"session_bridge","sessionId":"local","cwd":` + fmt.Sprintf("%q", cwd) + `,"pid":` + fmt.Sprint(os.Getpid()) + `,"status":"idle"}`
	if err := os.WriteFile(filepath.Join(sessionsDir, "bridge.json"), []byte(bridge), 0600); err != nil {
		t.Fatal(err)
	}
	transcriptDir := filepath.Join(home, ".claude", "projects", "-launch-project")
	if err := os.MkdirAll(transcriptDir, 0700); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(transcriptDir) })
	if err := os.WriteFile(filepath.Join(transcriptDir, "local.jsonl"), []byte("{\"type\":\"user\",\"uuid\":\"running\",\"message\":{\"content\":\"work\"}}\n"), 0600); err != nil {
		t.Fatal(err)
	}
	sessions, err := NewClaude(nil, home).List(context.Background())
	if err != nil || len(sessions) != 1 || sessions[0].Status != surface.StatusBusy {
		t.Fatalf("sessions=%+v err=%v", sessions, err)
	}
}

func TestClaudeObserveFindsTurnBeforeToolHeavyTail(t *testing.T) {
	path := filepath.Join(t.TempDir(), "transcript.jsonl")
	file, err := os.Create(path)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := file.WriteString(`{"type":"user","uuid":"human","message":{"content":"do the work"}}` + "\n"); err != nil {
		t.Fatal(err)
	}
	for index := 0; index < 4097; index++ {
		if _, err := fmt.Fprintf(file, `{"type":"user","uuid":"tool-%d","message":{"tool_use_id":"tool","content":"result"}}`+"\n", index); err != nil {
			t.Fatal(err)
		}
	}
	if err := file.Close(); err != nil {
		t.Fatal(err)
	}
	claude := NewClaude(nil, t.TempDir())
	session := &surface.Session{ID: "bridge", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Status: surface.StatusIdle, Transcript: path}
	observation, err := claude.Observe(context.Background(), session)
	if err != nil || observation.Status != surface.StatusBusy || observation.ActiveTurnID != "human" {
		t.Fatalf("inflight observation=%+v err=%v", observation, err)
	}
	testkit.AppendLines(t, path, `{"type":"assistant","uuid":"assistant","timestamp":"2026-08-06T01:00:00Z","message":{"id":"done","stop_reason":"end_turn","content":"complete"}}`, `{"type":"system","subtype":"stop_hook_summary"}`)
	observation, err = claude.Observe(context.Background(), session)
	if err != nil || observation.Status != surface.StatusIdle || observation.CompletedTurnID != "done" || observation.Reply == nil || observation.Reply.UserText != "do the work" {
		t.Fatalf("completed observation=%+v err=%v", observation, err)
	}
}

func TestClaudeObserveResetsAfterSameSizeReplacement(t *testing.T) {
	path := filepath.Join(t.TempDir(), "transcript.jsonl")
	old := `{"type":"user","uuid":"old","message":{"content":"old"}}` + "\n"
	new := `{"type":"user","uuid":"new","message":{"content":"new"}}` + "\n"
	if len(old) != len(new) {
		t.Fatalf("replacement lengths differ")
	}
	if err := os.WriteFile(path, []byte(old), 0600); err != nil {
		t.Fatal(err)
	}
	claude := NewClaude(nil, t.TempDir())
	session := &surface.Session{ID: "bridge", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Status: surface.StatusIdle, Transcript: path}
	if _, err := claude.Observe(context.Background(), session); err != nil {
		t.Fatal(err)
	}
	replacement := filepath.Join(filepath.Dir(path), "replacement.jsonl")
	if err := os.WriteFile(replacement, []byte(new), 0600); err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(replacement, path); err != nil {
		t.Fatal(err)
	}
	observation, err := claude.Observe(context.Background(), session)
	if err != nil || observation.Status != surface.StatusBusy || observation.ActiveTurnID != "new" || observation.CompletedTurnID != "" {
		t.Fatalf("replacement observation=%+v err=%v", observation, err)
	}
}

func TestClaudeObserveRejectsOversizedAppendedRecord(t *testing.T) {
	path := writeTranscript(t, `{"type":"user","uuid":"u1","message":{"content":"one"}}`)
	claude := NewClaude(nil, t.TempDir())
	session := &surface.Session{ID: "bridge", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Transcript: path}
	if _, err := claude.Observe(context.Background(), session); err != nil {
		t.Fatal(err)
	}
	testkit.AppendLines(t, path, strings.Repeat("x", maxClaudeTranscriptRecordBytes+1))
	if _, err := claude.Observe(context.Background(), session); err == nil {
		t.Fatal("oversized appended record was buffered instead of rejected")
	}
}

func TestClaudeObserveAndModelUseCompletedTranscript(t *testing.T) {
	path := writeTranscript(t, `
{"type":"user","uuid":"u1","message":{"content":"one"}}
{"type":"assistant","uuid":"a1","message":{"id":"m1","model":"model-a","stop_reason":"end_turn","content":[{"type":"text","text":"answer"}]}}
{"type":"user","uuid":"u2","message":{"content":"running"}}`)
	claude := NewClaude(nil, t.TempDir())
	session := &surface.Session{ID: "bridge", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Status: surface.StatusBusy, Transcript: path}
	observation, err := claude.Observe(context.Background(), session)
	if err != nil {
		t.Fatal(err)
	}
	if observation.ActiveTurnID != "u2" || observation.CompletedTurnID != "m1" || strings.Join(observation.InputTurnIDs, ",") != "u1" || observation.Reply.Text != "answer" {
		t.Fatalf("observation=%+v", observation)
	}
	model, err := claude.Model(context.Background(), session, "")
	if err != nil || model != "model-a" {
		t.Fatalf("model=%q err=%v", model, err)
	}
}

func TestClaudeInterruptedTurnIsNotReportedBusyOrComplete(t *testing.T) {
	path := writeTranscript(t, `
{"type":"user","uuid":"u1","message":{"content":"one"}}
{"type":"assistant","uuid":"a1","message":{"id":"m1","model":"model-a","stop_reason":"stop_sequence","content":[{"type":"text","text":"partial"}]}}`)
	claude := NewClaude(nil, t.TempDir())
	observation, err := claude.Observe(context.Background(), &surface.Session{ID: "bridge", Transcript: path})
	if err != nil || observation.Status == surface.StatusBusy || observation.CompletedTurnID != "" {
		t.Fatalf("observation=%+v err=%v", observation, err)
	}
	if err := claude.Stream(context.Background(), &surface.Session{ID: "bridge", Transcript: path}, "u1", func(surface.StreamEvent) {}, time.Second); err == nil || errors.Is(err, surface.ErrStreamWindow) {
		t.Fatalf("stream err=%v", err)
	}
}

func TestClaudeReportsAnInterruptedTurnAsTerminalWithItsError(t *testing.T) {
	path := writeTranscript(t, `
{"type":"user","uuid":"u1","message":{"content":"one"}}
{"type":"assistant","uuid":"a1","message":{"id":"m1","model":"model-a","stop_reason":"stop_sequence","content":[{"type":"text","text":"partial"}]}}`)
	observation, err := NewClaude(nil, t.TempDir()).Observe(context.Background(), &surface.Session{ID: "bridge", Transcript: path})
	if err != nil || observation.TerminalTurnID != "u1" || observation.TerminalError != "turn interrupted" || observation.CompletedTurnID != "" {
		t.Fatalf("observation=%+v err=%v", observation, err)
	}
}

func TestClaudeSaysWhenATurnInterruptedMidToolEnded(t *testing.T) {
	path := writeTranscript(t, `
{"type":"user","uuid":"u1","timestamp":"2026-11-29T00:00:00.000Z","message":{"content":"one"}}
{"type":"assistant","uuid":"a1","timestamp":"2026-11-29T00:00:01.000Z","message":{"id":"m1","model":"model-a","stop_reason":"tool_use","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{}}]}}
{"type":"user","uuid":"u2","timestamp":"2026-11-29T00:00:05.000Z","message":{"content":[{"type":"text","text":"[Request interrupted by user for tool use]"}]}}`)
	observation, err := NewClaude(nil, t.TempDir()).Observe(context.Background(), &surface.Session{ID: "bridge", Transcript: path})
	want := time.Date(2026, 11, 29, 0, 0, 5, 0, time.UTC)
	if err != nil || observation.TerminalTurnID != "u1" || observation.TerminalError != "turn interrupted" || !observation.TerminalAt.Equal(want) {
		t.Fatalf("observation=%+v err=%v, want u1 interrupted at %v", observation, err, want)
	}
}

func TestClaudeTurnThatEndedWithNoAssistantRecordIsTerminalOnlyOnceIdleFollowsIt(t *testing.T) {
	started := time.Now().Add(-time.Minute).UTC().Truncate(time.Millisecond)
	path := writeTranscript(t, `{"type":"user","uuid":"u1","timestamp":"`+started.Format(time.RFC3339Nano)+`","origin":{"kind":"human"},"message":{"role":"user","content":"one"}}`)
	pid := os.Getpid()
	session := func() *surface.Session {
		return &surface.Session{ID: "conversation", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeHost, PID: pid, Status: surface.StatusIdle, Transcript: path}
	}
	for name, test := range map[string]struct {
		status string
		at     time.Time
		want   string
	}{
		"idle from before the turn": {"idle", started.Add(-time.Second), ""},
		"still working":             {"busy", started.Add(time.Second), ""},
		"idle after the turn":       {"idle", started.Add(time.Second), "u1"},
	} {
		t.Run(name, func(t *testing.T) {
			home := t.TempDir()
			writePeerRecord(t, home, pid, map[string]any{"pid": pid, "sessionId": "conversation", "status": test.status, "statusUpdatedAt": float64(test.at.UnixMilli()), "updatedAt": float64(test.at.UnixMilli())})
			observation, err := NewClaude(nil, home).Observe(context.Background(), session())
			if err != nil || observation.TerminalTurnID != test.want || observation.TerminalError != "" {
				t.Fatalf("observation=%+v err=%v", observation, err)
			}
		})
	}
}

func TestClaudeFinishedTurnWithNoTextStillCompletes(t *testing.T) {
	path := writeTranscript(t, `
{"type":"user","uuid":"u1","message":{"content":"one"}}
{"type":"assistant","uuid":"a1","message":{"id":"m1","model":"model-a","stop_reason":"end_turn","content":[{"type":"thinking","thinking":"nothing to say"}]}}
{"type":"system","subtype":"turn_duration"}`)
	observation, err := NewClaude(nil, t.TempDir()).Observe(context.Background(), &surface.Session{ID: "bridge", Transcript: path})
	if err != nil || observation.CompletedTurnID != "m1" || observation.Reply == nil || !observation.Reply.Done || observation.Reply.Text != "" {
		t.Fatalf("observation=%+v err=%v", observation, err)
	}
}

func TestClaudeStreamTreatsUserInterruptMarkerAsTargetedFailure(t *testing.T) {
	path := writeTranscript(t, `
{"type":"user","uuid":"u1","message":{"content":"one"}}
{"type":"assistant","uuid":"a1","message":{"id":"m1","stop_reason":null,"content":[{"type":"text","text":"partial"}]}}
{"type":"user","uuid":"interrupt","message":{"content":"[Request interrupted by user]"}}`)
	claude := NewClaude(nil, t.TempDir())
	err := claude.Stream(context.Background(), &surface.Session{ID: "bridge", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Transcript: path}, "u1", func(surface.StreamEvent) {}, time.Second)
	if err == nil || errors.Is(err, surface.ErrStreamWindow) {
		t.Fatalf("stream err=%v", err)
	}
}

func TestClaudeStreamDoesNotDuplicateTurnDurationCompletion(t *testing.T) {
	path := writeTranscript(t, `{"type":"user","uuid":"u1","message":{"content":"one"}}`)
	session := seededClaudeStreamSession(t, path, "")
	go func() {
		time.Sleep(50 * time.Millisecond)
		file, _ := os.OpenFile(path, os.O_APPEND|os.O_WRONLY, 0600)
		defer file.Close()
		file.WriteString(`{"type":"assistant","uuid":"a1","message":{"id":"m1","stop_reason":"end_turn","content":[{"type":"text","text":"answer"}]}}
{"type":"system","subtype":"turn_duration","content":"done"}
{"type":"user","uuid":"u2","message":{"content":"two"}}
{"type":"assistant","uuid":"a2","message":{"id":"m2","stop_reason":"end_turn","content":[{"type":"text","text":"second answer"}]}}
{"type":"system","subtype":"turn_duration","content":"done"}
`)
	}()
	claude := NewClaude(nil, t.TempDir())
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	done := map[string]int{}
	err := claude.Stream(ctx, session, "", func(event surface.StreamEvent) {
		if event.Kind == "done" {
			done[event.TurnID]++
			if len(done) == 2 {
				cancel()
			}
		}
	}, time.Second)
	if err != context.Canceled || done["u1"] != 1 || done["u2"] != 1 {
		t.Fatalf("stream err=%v done=%v", err, done)
	}
}

func seededClaudeStreamSession(t *testing.T, path, transport string) *surface.Session {
	t.Helper()
	seed, err := surfacetest.ReadTimeline(context.Background(), timelineClaude(), path, 0, 20)
	if err != nil || !seed.TranscriptOffsetSet || seed.TranscriptIdentity == "" {
		t.Fatalf("seed=%+v err=%v", seed, err)
	}
	return &surface.Session{ID: "bridge", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Transport: transport, Transcript: path, HasLocal: true, TranscriptOffset: seed.TranscriptOffset, TranscriptOffsetSet: true, TranscriptIdentity: seed.TranscriptIdentity}
}

func TestAClaudeWindowShorterThanItsTurnReplayStillReadsWhatWasAppended(t *testing.T) {
	var history strings.Builder
	history.WriteString(`{"type":"user","uuid":"u1","message":{"content":"long turn"}}` + "\n")
	block := strings.Repeat("x", 4096)
	for record := 0; record < 500; record++ {
		fmt.Fprintf(&history, `{"type":"assistant","uuid":"a%d","message":{"id":"m%d","content":[{"type":"text","text":%q}]}}`+"\n", record, record, block)
	}
	history.WriteString(`{"type":"system","subtype":"turn_duration","durationMs":10}` + "\n")
	history.WriteString(`{"type":"user","uuid":"u2","message":{"content":"next turn"}}` + "\n")
	path := writeTranscript(t, history.String())
	session := seededClaudeStreamSession(t, path, "")
	testkit.AppendFile(t, path, `{"type":"assistant","uuid":"after","message":{"id":"after","content":[{"type":"text","text":"written after the seed"}]}}`+"\n")
	var texts []string
	err := NewClaude(nil, t.TempDir()).Stream(context.Background(), session, "", func(event surface.StreamEvent) {
		if event.Text != "" {
			texts = append(texts, event.Text)
		}
	}, 5*time.Millisecond)
	if !errors.Is(err, surface.ErrStreamWindow) || len(texts) != 1 || texts[0] != "written after the seed" {
		t.Fatalf("err=%v texts=%q", err, texts)
	}
}

func TestAStreamWindowThatHasAlreadyRunOutStillReadsOnce(t *testing.T) {
	claudePath := writeTranscript(t, `{"type":"user","uuid":"u1","message":{"content":"first"}}`+"\n")
	claudeSession := seededClaudeStreamSession(t, claudePath, "")
	testkit.AppendFile(t, claudePath, `{"type":"user","uuid":"u2","message":{"content":"appended"}}`+"\n")
	codexRecord := fmt.Sprintf(`{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"CommandExecution","stdout":%q}}}`+"\n", "appended")
	codexSession := &surface.Session{ID: "codex", Transcript: surfacetest.TimelineFixture(t, codexRecord), TranscriptOffsetSet: true}
	for name, stream := range map[string]func(func(surface.StreamEvent)) error{
		"claude": func(onEvent func(surface.StreamEvent)) error {
			return NewClaude(nil, t.TempDir()).Stream(context.Background(), claudeSession, "", onEvent, 0)
		},
		"codex": func(onEvent func(surface.StreamEvent)) error {
			return surfacetest.InDaemon(codexsurface.NewCodex("")).Stream(context.Background(), codexSession, "", onEvent, 0)
		},
	} {
		var texts []string
		err := stream(func(event surface.StreamEvent) {
			if event.Text != "" {
				texts = append(texts, event.Text)
			}
		})
		if !errors.Is(err, surface.ErrStreamWindow) || len(texts) != 1 || !strings.Contains(texts[0], "appended") {
			t.Errorf("%s: err=%v texts=%q", name, err, texts)
		}
	}
}

func TestClaudeSourceStreamResumesAtSeedBoundaryWithoutReplayingHistory(t *testing.T) {
	var history strings.Builder
	for turn := 1; turn <= 30; turn++ {
		fmt.Fprintf(&history, `{"type":"user","uuid":"u%d","message":{"content":"question number %d"}}`+"\n", turn, turn)
		fmt.Fprintf(&history, `{"type":"assistant","uuid":"a%d","message":{"id":"m%d","stop_reason":"end_turn","content":[{"type":"text","text":"answer number %d"}]}}`+"\n", turn, turn, turn)
	}
	path := writeTranscript(t, history.String())
	session := seededClaudeStreamSession(t, path, "")
	appended := `{"type":"user","uuid":"between","message":{"content":"written between seed and tail"}}` + "\n"
	file, err := os.OpenFile(path, os.O_APPEND|os.O_WRONLY, 0600)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := file.WriteString(appended); err != nil {
		t.Fatal(err)
	}
	file.Close()
	claude := NewClaude(nil, t.TempDir())
	if _, err := claude.Observe(context.Background(), session); err != nil {
		t.Fatal(err)
	}
	collect := func() []surface.StreamEvent {
		var events []surface.StreamEvent
		err := claude.Stream(context.Background(), session, "", func(event surface.StreamEvent) {
			if event.Kind != "commands" {
				events = append(events, event)
			}
		}, 150*time.Millisecond)
		if !errors.Is(err, surface.ErrStreamWindow) {
			t.Fatalf("stream err=%v", err)
		}
		return events
	}
	events := collect()
	if len(events) != 1 || events[0].Text != "written between seed and tail" {
		t.Fatalf("first window replayed history or missed the handoff gap: %+v", events)
	}
	if again := collect(); len(again) != 0 {
		t.Fatalf("restarted window re-emitted events: %+v", again)
	}
}

func TestClaudeObserveDerivesTurnStateFromTranscript(t *testing.T) {
	const completed = `
{"type":"user","uuid":"u1","message":{"content":"one"}}
{"type":"assistant","uuid":"a1","message":{"id":"m1","model":"model-a","stop_reason":"end_turn","content":[{"type":"text","text":"answer"}]}}
{"type":"system","subtype":"stop_hook_summary"}`
	live := os.Getpid()
	notBusy := func(t *testing.T, observation *surface.TurnObservation) {
		t.Helper()
		if observation.Status == surface.StatusBusy || observation.ActiveTurnID != "" {
			t.Fatalf("observation=%+v", observation)
		}
	}
	for _, test := range []struct {
		name       string
		transcript string
		session    surface.Session
		check      func(*testing.T, *surface.TurnObservation)
	}{
		{
			name: "completed turn clears previously busy status", transcript: completed,
			session: surface.Session{Status: surface.StatusBusy},
			check: func(t *testing.T, o *surface.TurnObservation) {
				if o.Status != surface.StatusIdle || o.ActiveTurnID != "" || o.CompletedTurnID != "m1" {
					t.Fatalf("observation=%+v", o)
				}
			},
		},
		{
			name: "completion overrides unknown remote status", transcript: completed,
			session: surface.Session{Status: surface.StatusUnknown},
			check: func(t *testing.T, o *surface.TurnObservation) {
				if o.Status != surface.StatusIdle || o.ActiveTurnID != "" {
					t.Fatalf("observation=%+v", o)
				}
			},
		},
		{
			name: "completion overrides stale offline status for live process", transcript: completed,
			session: surface.Session{PID: live, Status: surface.StatusOffline},
			check: func(t *testing.T, o *surface.TurnObservation) {
				if o.Status != surface.StatusIdle || o.ActiveTurnID != "" {
					t.Fatalf("observation=%+v", o)
				}
			},
		},
		{
			name: "completed turn does not revive offline session", transcript: completed,
			session: surface.Session{Status: surface.StatusOffline},
			check: func(t *testing.T, o *surface.TurnObservation) {
				if o.Status != surface.StatusOffline || o.ActiveTurnID != "" {
					t.Fatalf("observation=%+v", o)
				}
			},
		},
		{
			name: "empty transcript keeps busy", transcript: "",
			session: surface.Session{PID: live, Status: surface.StatusBusy},
			check: func(t *testing.T, o *surface.TurnObservation) {
				if o.Status != surface.StatusBusy || o.ActiveTurnID != "" {
					t.Fatalf("observation=%+v", o)
				}
			},
		},
		{
			name: "empty transcript does not prove idle", transcript: "",
			session: surface.Session{PID: live, Status: surface.StatusIdle},
			check: func(t *testing.T, o *surface.TurnObservation) {
				if o.Status != surface.StatusUnknown || o.ActiveTurnID != "" {
					t.Fatalf("observation=%+v", o)
				}
			},
		},
		{
			name: "max_tokens releases turn without completion",
			transcript: `
{"type":"user","uuid":"u1","message":{"content":"one"}}
{"type":"assistant","uuid":"a1","message":{"id":"m1","stop_reason":"max_tokens","content":[{"type":"text","text":"partial"}]}}`,
			session: surface.Session{Status: surface.StatusBusy},
			check: func(t *testing.T, o *surface.TurnObservation) {
				if o.Status != surface.StatusIdle || o.ActiveTurnID != "" || o.CompletedTurnID != "" {
					t.Fatalf("observation=%+v", o)
				}
			},
		},
		{
			name: "context window exhaustion releases turn without completion",
			transcript: `
{"type":"user","uuid":"u1","message":{"content":"one"}}
{"type":"assistant","uuid":"a1","message":{"id":"m1","stop_reason":"model_context_window_exceeded","content":[{"type":"text","text":"partial"}]}}`,
			session: surface.Session{Status: surface.StatusBusy},
			check: func(t *testing.T, o *surface.TurnObservation) {
				if o.Status != surface.StatusIdle || o.ActiveTurnID != "" || o.CompletedTurnID != "" {
					t.Fatalf("observation=%+v", o)
				}
			},
		},
		{
			name: "turn duration closes tool-ending turn",
			transcript: `
{"type":"user","uuid":"u1","message":{"content":"work"}}
{"type":"assistant","uuid":"a1","message":{"id":"m1","stop_reason":"tool_use","content":[{"type":"text","text":"done"}]}}
{"type":"user","uuid":"tool-result","message":{"content":[{"type":"tool_result","tool_use_id":"tool1","content":"ok"}]}}
{"type":"system","subtype":"turn_duration","timestamp":"2026-07-19T01:29:40.594Z"}`,
			session: surface.Session{Status: surface.StatusBusy},
			check: func(t *testing.T, o *surface.TurnObservation) {
				if o.Status != surface.StatusIdle || o.CompletedTurnID != "m1" || o.Reply == nil || o.Reply.Text != "done" {
					t.Fatalf("observation=%+v", o)
				}
			},
		},
		{
			name: "stop hooks close a turn whose last reply was empty",
			transcript: `
{"type":"user","uuid":"u1","message":{"content":"work"}}
{"type":"assistant","uuid":"a1","message":{"id":"m1","stop_reason":"tool_use","content":[{"type":"text","text":"done"},{"type":"tool_use","id":"tool1","name":"mcp__agenthail__agenthail_end_turn","input":{}}]}}
{"type":"user","uuid":"tool-result","message":{"content":[{"type":"tool_result","tool_use_id":"tool1","content":"ok"}]}}
{"type":"api-request","timestamp":"2026-07-19T01:29:39.000Z"}
{"type":"system","subtype":"stop_hook_summary","hookCount":1,"hookErrors":[],"preventedContinuation":false,"timestamp":"2026-07-19T01:29:40.594Z"}`,
			session: surface.Session{Status: surface.StatusBusy},
			check: func(t *testing.T, o *surface.TurnObservation) {
				if o.Status != surface.StatusIdle || o.CompletedTurnID != "m1" || o.Reply == nil || o.Reply.Text != "done" {
					t.Fatalf("observation=%+v", o)
				}
			},
		},
		{
			name: "a blocking stop hook keeps the turn going",
			transcript: `
{"type":"user","uuid":"u1","message":{"content":"work"}}
{"type":"assistant","uuid":"a1","message":{"id":"m1","stop_reason":"tool_use","content":[{"type":"text","text":"checking"},{"type":"tool_use","id":"tool1","name":"Bash","input":{}}]}}
{"type":"user","uuid":"tool-result","message":{"content":[{"type":"tool_result","tool_use_id":"tool1","content":"ok"}]}}
{"type":"user","uuid":"feedback","isMeta":true,"message":{"content":"Stop hook feedback:\nfix the type errors before stopping"}}
{"type":"system","subtype":"stop_hook_summary","hookCount":1,"hookErrors":["fix the type errors before stopping"],"preventedContinuation":false}
{"type":"assistant","uuid":"a2","message":{"id":"m2","stop_reason":"tool_use","content":[{"type":"text","text":"fixing"},{"type":"tool_use","id":"tool2","name":"Bash","input":{}}]}}`,
			session: surface.Session{PID: live, Status: surface.StatusBusy},
			check: func(t *testing.T, o *surface.TurnObservation) {
				if o.Status != surface.StatusBusy || o.CompletedTurnID != "" {
					t.Fatalf("observation=%+v", o)
				}
			},
		},
		{
			name: "completion older than bridge activity does not clear a new busy turn",
			transcript: `
{"type":"user","uuid":"u1","timestamp":"2026-07-19T01:00:00Z","message":{"content":"one"}}
{"type":"assistant","uuid":"a1","timestamp":"2026-07-19T01:00:01Z","message":{"id":"m1","stop_reason":"end_turn","content":[{"type":"text","text":"answer"}]}}
{"type":"system","subtype":"stop_hook_summary"}`,
			session: surface.Session{Status: surface.StatusBusy, LastActive: time.Date(2026, 7, 19, 1, 5, 0, 0, time.UTC)},
			check: func(t *testing.T, o *surface.TurnObservation) {
				if o.Status != surface.StatusBusy {
					t.Fatalf("observation=%+v", o)
				}
			},
		},
		{
			name: "user interrupt marker terminates partial turn",
			transcript: `
{"type":"user","uuid":"u1","message":{"content":"long answer"}}
{"type":"assistant","uuid":"a1","message":{"id":"m1","stop_reason":null,"content":[{"type":"text","text":"partial"}]}}
{"type":"user","uuid":"interrupt","message":{"content":"[Request interrupted by user]"}}`,
			check: func(t *testing.T, o *surface.TurnObservation) {
				notBusy(t, o)
				if o.CompletedTurnID != "" {
					t.Fatalf("observation=%+v", o)
				}
			},
		},
		{
			name: "slash commands are not active turns",
			transcript: completed + `
{"type":"user","uuid":"command","message":{"content":"/compact"}}
{"type":"user","uuid":"metadata","message":{"content":"<command-name>/compact</command-name>\n<command-args></command-args>"}}
{"type":"system","subtype":"local_command","content":"<local-command-stdout>Compacted</local-command-stdout>"}`,
			check: func(t *testing.T, o *surface.TurnObservation) {
				notBusy(t, o)
				if o.CompletedTurnID != "m1" {
					t.Fatalf("observation=%+v", o)
				}
			},
		},
		{
			name: "compaction summary is not an active turn",
			transcript: completed + `
{"type":"system","subtype":"compact_boundary","content":"Conversation compacted"}
{"type":"user","uuid":"summary","message":{"content":"This session is being continued from a previous conversation that ran out of context. The summary below covers the earlier portion."}}`,
			check: func(t *testing.T, o *surface.TurnObservation) {
				notBusy(t, o)
				if o.CompletedTurnID != "m1" {
					t.Fatalf("observation=%+v", o)
				}
			},
		},
		{
			name:       "pending compact does not revive offline session",
			transcript: `{"type":"user","uuid":"compact","message":{"content":"/compact"}}`,
			session:    surface.Session{Status: surface.StatusOffline},
			check: func(t *testing.T, o *surface.TurnObservation) {
				if o.Status != surface.StatusOffline || o.ActiveTurnID != "" {
					t.Fatalf("observation=%+v", o)
				}
			},
		},
		{
			name: "compact boundary does not consume a following compact",
			transcript: `
{"type":"user","uuid":"c1","message":{"content":"/compact"}}
{"type":"user","uuid":"c2","message":{"content":"/compact"}}
{"type":"system","subtype":"compact_boundary","content":"Conversation compacted"}
{"type":"user","message":{"content":"<command-name>/compact</command-name><command-args></command-args>"}}
{"type":"user","message":{"content":"<local-command-stdout>Compacted</local-command-stdout>"}}`,
			session: surface.Session{Status: surface.StatusIdle},
			check: func(t *testing.T, o *surface.TurnObservation) {
				if o.Status != surface.StatusBusy {
					t.Fatalf("second compact was not pending: observation=%+v", o)
				}
			},
		},
		{
			name: "compact completion uses timestamps across reordered records",
			transcript: `
{"type":"user","timestamp":"2026-07-18T08:09:58.695Z","message":{"content":"/compact"}}
{"type":"system","subtype":"compact_boundary","timestamp":"2026-07-18T08:12:08.605Z","content":"Conversation compacted"}
{"type":"user","timestamp":"2026-07-18T08:12:08.359Z","message":{"content":"This session is being continued from a previous conversation that ran out of context. The summary below covers the earlier portion."}}
{"type":"user","timestamp":"2026-07-18T08:09:58.696Z","message":{"content":"<command-name>/compact</command-name><command-args></command-args>"}}`,
			session: surface.Session{Status: surface.StatusIdle},
			check:   notBusy,
		},
		{
			name: "compact followed by a completed turn is not pending",
			transcript: `
{"type":"user","timestamp":"2026-07-19T07:30:52.908Z","message":{"content":"/compact"}}
{"type":"assistant","timestamp":"2026-07-19T07:43:04.867Z","message":{"id":"m1","stop_reason":"end_turn","content":[{"type":"text","text":"done"}]}}
{"type":"system","subtype":"turn_duration","timestamp":"2026-07-19T07:43:04.906Z"}`,
			session: surface.Session{Status: surface.StatusIdle},
			check:   notBusy,
		},
	} {
		t.Run(test.name, func(t *testing.T) {
			session := test.session
			session.ID = "bridge"
			session.Transcript = writeTranscript(t, test.transcript)
			observation, err := NewClaude(nil, t.TempDir()).Observe(context.Background(), &session)
			if err != nil {
				t.Fatal(err)
			}
			test.check(t, observation)
		})
	}
}

func TestClaudeCompactRemainsBusyUntilCommandCompletes(t *testing.T) {
	path := writeTranscript(t, `
{"type":"user","uuid":"u1","message":{"content":"one"}}
{"type":"assistant","uuid":"a1","message":{"id":"m1","stop_reason":"end_turn","content":[{"type":"text","text":"answer"}]}}
{"type":"user","uuid":"compact","message":{"content":"/compact"}}`)
	claude := NewClaude(nil, t.TempDir())
	session := &surface.Session{ID: "bridge", Status: surface.StatusIdle, Transcript: path}

	observation, err := claude.Observe(context.Background(), session)
	if err != nil || observation.Status != surface.StatusBusy || observation.ActiveTurnID != "compact" {
		t.Fatalf("pending observation=%+v err=%v", observation, err)
	}

	file, err := os.OpenFile(path, os.O_APPEND|os.O_WRONLY, 0600)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := file.WriteString("{\"type\":\"user\",\"message\":{\"content\":\"<command-name>/compact</command-name><command-args></command-args>\"}}\n{\"type\":\"system\",\"subtype\":\"local_command\",\"content\":\"<local-command-stdout>Not enough messages to compact.</local-command-stdout>\"}\n"); err != nil {
		file.Close()
		t.Fatal(err)
	}
	if err := file.Close(); err != nil {
		t.Fatal(err)
	}

	observation, err = claude.Observe(context.Background(), session)
	if err != nil || observation.Status != surface.StatusIdle || observation.ActiveTurnID != "" {
		t.Fatalf("completed observation=%+v err=%v", observation, err)
	}
}

func TestClaudeStreamUsesSessionTranscriptAndStandaloneActiveTurn(t *testing.T) {
	path := writeTranscript(t, `{"type":"user","uuid":"u1","message":{"content":"one"}}`)
	claude := NewClaude(nil, t.TempDir())
	session := &surface.Session{ID: "bridge", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Transcript: path}
	go func() {
		time.Sleep(50 * time.Millisecond)
		file, _ := os.OpenFile(path, os.O_APPEND|os.O_WRONLY, 0600)
		defer file.Close()
		file.WriteString("{\"type\":\"assistant\",\"uuid\":\"a1\",\"message\":{\"id\":\"m1\",\"stop_reason\":\"end_turn\",\"content\":[{\"type\":\"text\",\"text\":\"answer\"}]}}\n{\"type\":\"system\",\"subtype\":\"stop_hook_summary\"}\n")
	}()
	var events []surface.StreamEvent
	err := claude.Stream(context.Background(), session, "u1", func(event surface.StreamEvent) { events = append(events, event) }, time.Second)
	if err != nil {
		t.Fatal(err)
	}
	var user, assistant, done *surface.StreamEvent
	for index := range events {
		event := &events[index]
		switch {
		case event.Role == "user":
			user = event
		case event.Role == "assistant" && event.Kind == "message":
			assistant = event
		case event.Kind == "done":
			done = event
		}
	}
	if user == nil || assistant == nil || done == nil || assistant.Text != "answer" || assistant.TurnID != "u1" || done.TurnID != "u1" {
		t.Fatalf("events=%+v", events)
	}
	if assistant.ProviderKey == "" || !strings.HasPrefix(assistant.ProviderKey, "timeline:") || assistant.CallID != "" {
		t.Fatalf("assistant identity=%+v", assistant)
	}
}

func TestClaudeStreamSupportsUDSTranscriptTail(t *testing.T) {
	path := writeTranscript(t, `{"type":"user","uuid":"u1","message":{"content":"one"}}`)
	claude := NewClaude(nil, t.TempDir())
	session := seededClaudeStreamSession(t, path, "uds")
	go func() {
		time.Sleep(50 * time.Millisecond)
		file, _ := os.OpenFile(path, os.O_APPEND|os.O_WRONLY, 0600)
		defer file.Close()
		file.WriteString(`{"type":"assistant","uuid":"a1","message":{"id":"m1","stop_reason":"end_turn","content":[{"type":"text","text":"answer"}]}}` + "\n" + `{"type":"system","subtype":"stop_hook_summary"}` + "\n")
	}()
	var events []surface.StreamEvent
	streamContext, cancel := context.WithCancel(context.Background())
	err := claude.Stream(streamContext, session, "", func(event surface.StreamEvent) {
		if event.Kind == "commands" {
			return
		}
		events = append(events, event)
		if event.Kind == "done" {
			cancel()
		}
	}, time.Second)
	if err != context.Canceled {
		t.Fatalf("stream err=%v", err)
	}
	if len(events) != 2 || events[0].Kind != "message" || events[0].Text != "answer" || events[0].TurnID != "u1" || events[1].Kind != "done" {
		t.Fatalf("events=%+v", events)
	}
	page, err := surfacetest.ReadTimeline(context.Background(), timelineClaude(), path, 0, 20)
	if err != nil || len(page.Items) != 3 || page.Items[1].ID != events[0].ID || page.Items[1].TurnID != "u1" || page.Items[2].Kind != "done" || page.Items[2].ID != events[1].ID || page.Items[2].TurnID != "u1" {
		t.Fatalf("page/live identity mismatch: page=%+v live=%q err=%v", page, events[0].ID, err)
	}
}

func TestClaudeUDSStreamRejectsUUIDSpecificCorrelation(t *testing.T) {
	path := writeTranscript(t, `{"type":"user","uuid":"u1","message":{"content":"one"}}`)
	claude := NewClaude(nil, t.TempDir())
	err := claude.Stream(context.Background(), &surface.Session{ID: "bridge", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Transport: "uds", Transcript: path}, "u1", func(surface.StreamEvent) {}, time.Second)
	if err != surface.ErrUnsupported {
		t.Fatalf("err=%v", err)
	}
}

func TestClaudeUDSStreamPreservesFutureToolCallAndResultCorrelation(t *testing.T) {
	path := writeTranscript(t, `{"type":"user","uuid":"u1","message":{"content":"inspect"}}`)
	claude := NewClaude(nil, t.TempDir())
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	go func() {
		time.Sleep(50 * time.Millisecond)
		file, _ := os.OpenFile(path, os.O_APPEND|os.O_WRONLY, 0600)
		defer file.Close()
		file.WriteString(`{"type":"assistant","uuid":"a1","message":{"id":"m1","stop_reason":null,"content":[{"type":"tool_use","id":"call-1","name":"Read","input":{"path":"x"}}]}}` + "\n")
		file.WriteString(`{"type":"user","uuid":"u-tool","message":{"content":[{"type":"tool_result","tool_use_id":"call-1","content":"contents"}]}}` + "\n")
		file.WriteString(`{"type":"assistant","uuid":"a2","message":{"id":"m1","stop_reason":"end_turn","content":[{"type":"text","text":"done"}]}}` + "\n" + `{"type":"system","subtype":"stop_hook_summary"}` + "\n")
	}()
	var events []surface.StreamEvent
	err := claude.Stream(ctx, &surface.Session{ID: "bridge", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Transport: "uds", Transcript: path}, "", func(event surface.StreamEvent) {
		events = append(events, event)
		if event.Kind == "done" {
			cancel()
		}
	}, time.Second)
	if err != context.Canceled {
		t.Fatalf("err=%v events=%+v", err, events)
	}
	var call, result bool
	for _, event := range events {
		if event.Kind == "toolCall" && event.CallID == "call-1" && event.Title == "Read" {
			call = true
		}
		if event.Kind == "toolResult" && event.CallID == "call-1" {
			result = true
		}
	}
	if !call || !result {
		t.Fatalf("events=%+v", events)
	}
}

func TestClaudeStreamWaitsForNewTurnAfterCompletedBaseline(t *testing.T) {
	path := writeTranscript(t, `
{"type":"user","uuid":"u1","message":{"content":"one"}}
{"type":"assistant","uuid":"a1","message":{"id":"m1","stop_reason":"end_turn","content":[{"type":"text","text":"answer"}]}}`)
	claude := NewClaude(nil, t.TempDir())
	var events []surface.StreamEvent
	err := claude.Stream(context.Background(), &surface.Session{ID: "bridge", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Transcript: path}, "u2", func(event surface.StreamEvent) {
		events = append(events, event)
	}, 350*time.Millisecond)
	if !errors.Is(err, surface.ErrStreamWindow) {
		t.Fatalf("stream err=%v", err)
	}
	if len(events) != 0 {
		t.Fatalf("events=%+v", events)
	}
}

// shrinkClaudeObservationWindow lets overlap tests exceed the initial
// observation window without writing tens of megabytes.
func shrinkClaudeObservationWindow(t *testing.T) {
	t.Helper()
	original := initialClaudeObservationBytes
	initialClaudeObservationBytes = 1 << 20
	t.Cleanup(func() { initialClaudeObservationBytes = original })
}

func TestClaudeStreamKeepsTargetTurnAcrossLongTranscriptOverlap(t *testing.T) {
	shrinkClaudeObservationWindow(t)
	path := writeTranscript(t, `{"type":"user","uuid":"target","message":{"content":"inspect"}}`)
	claude := NewClaude(nil, t.TempDir())
	if _, err := claude.Observe(context.Background(), &surface.Session{ID: "bridge", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Transcript: path}); err != nil {
		t.Fatal(err)
	}
	file, err := os.OpenFile(path, os.O_APPEND|os.O_WRONLY, 0600)
	if err != nil {
		t.Fatal(err)
	}
	padding := `{"type":"system","subtype":"background"}` + "\n"
	for written := int64(0); written < initialClaudeObservationBytes+(1<<20); written += int64(len(padding)) {
		if _, err := file.WriteString(padding); err != nil {
			file.Close()
			t.Fatal(err)
		}
	}
	if _, err := file.WriteString(`{"type":"assistant","uuid":"assistant-target","message":{"id":"target-answer","stop_reason":"end_turn","content":[{"type":"text","text":"target answer"}]}}` + "\n" + `{"type":"system","subtype":"stop_hook_summary"}` + "\n"); err != nil {
		file.Close()
		t.Fatal(err)
	}
	if err := file.Close(); err != nil {
		t.Fatal(err)
	}
	var events []surface.StreamEvent
	err = claude.Stream(context.Background(), &surface.Session{ID: "bridge", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Transcript: path}, "target", func(event surface.StreamEvent) {
		events = append(events, event)
	}, 3*time.Second)
	if err != nil {
		t.Fatal(err)
	}
	var sawAnswer, sawDone bool
	for _, event := range events {
		if event.TurnID != "target" {
			t.Fatalf("event escaped target turn: %+v", event)
		}
		if event.Kind == "message" && event.Text == "target answer" {
			sawAnswer = true
		}
		if event.Kind == "done" {
			sawDone = true
		}
	}
	if !sawAnswer || !sawDone {
		t.Fatalf("events=%+v", events)
	}
}

func TestClaudeStreamDoesNotCreditOlderTurnCompletionInOverlapToNewestTurn(t *testing.T) {
	shrinkClaudeObservationWindow(t)
	path := writeTranscript(t, `{"type":"user","uuid":"older","message":{"content":"first"}}`)
	file, err := os.OpenFile(path, os.O_APPEND|os.O_WRONLY, 0600)
	if err != nil {
		t.Fatal(err)
	}
	padding := `{"type":"system","subtype":"background"}` + "\n"
	for written := int64(0); written < initialClaudeObservationBytes+(1<<20); written += int64(len(padding)) {
		if _, err := file.WriteString(padding); err != nil {
			file.Close()
			t.Fatal(err)
		}
	}
	for _, record := range []string{
		`{"type":"assistant","uuid":"assistant-older","message":{"id":"older-answer","stop_reason":"end_turn","content":[{"type":"text","text":"older answer"}]}}`,
		`{"type":"system","subtype":"turn_duration","durationMs":10}`,
		`{"type":"user","uuid":"newest","message":{"content":"second"}}`,
	} {
		if _, err := file.WriteString(record + "\n"); err != nil {
			file.Close()
			t.Fatal(err)
		}
	}
	if err := file.Close(); err != nil {
		t.Fatal(err)
	}
	claude := NewClaude(nil, t.TempDir())
	var events []surface.StreamEvent
	err = claude.Stream(context.Background(), &surface.Session{ID: "bridge", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Transcript: path}, "newest", func(event surface.StreamEvent) {
		events = append(events, event)
	}, 300*time.Millisecond)
	if !errors.Is(err, surface.ErrStreamWindow) {
		t.Fatalf("stream err=%v events=%+v", err, events)
	}
	for _, event := range events {
		if event.Kind == "done" || event.Text == "older answer" {
			t.Fatalf("older turn credited to newest: %+v", event)
		}
	}
}

func TestClaudeTranscriptPreservesMultiMegabyteUnicodeReply(t *testing.T) {
	reply := strings.Repeat("界", 2*1024*1024)
	record, err := json.Marshal(map[string]any{"type": "assistant", "uuid": "a", "message": map[string]any{"id": "m", "model": "model-a", "stop_reason": "end_turn", "content": []map[string]string{{"type": "text", "text": reply}}}})
	if err != nil {
		t.Fatal(err)
	}
	path := writeTranscript(t, `{"type":"user","uuid":"u","message":{"content":"long"}}`+"\n"+string(record)+"\n"+`{"type":"system","subtype":"stop_hook_summary"}`)
	observation, err := NewClaude(nil, t.TempDir()).Observe(context.Background(), &surface.Session{ID: "bridge", Transcript: path})
	if err != nil || observation.CompletedTurnID != "m" || observation.Reply == nil {
		t.Fatalf("observation=%+v err=%v", observation, err)
	}
	if observation.Reply.Text != reply {
		t.Fatalf("reply_bytes=%d want=%d", len(observation.Reply.Text), len(reply))
	}
}

func TestClaudeLatestModelScansBackwardAcrossChunks(t *testing.T) {
	originalChunk, originalBudget := claudeModelScanChunkBytes, initialClaudeObservationBytes
	t.Cleanup(func() { claudeModelScanChunkBytes, initialClaudeObservationBytes = originalChunk, originalBudget })
	claudeModelScanChunkBytes = 7
	older := `{"type":"assistant","uuid":"a1","message":{"id":"m1","model":"model-old","content":"x"}}`
	newer := `{"type":"assistant","uuid":"a2","message":{"id":"m2","model":"model-new","content":"y"}}`
	later := `{"type":"user","uuid":"u3","message":{"content":"mentions \"model\" in prose"}}`
	partial := `{"type":"assistant","uuid":"a4","message":{"model":"model-unfinished"}}`
	path := writeTranscript(t, older+"\n"+newer+"\n"+later)
	file, err := os.OpenFile(path, os.O_APPEND|os.O_WRONLY, 0600)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := file.WriteString(partial); err != nil {
		t.Fatal(err)
	}
	file.Close()
	claude := NewClaude(nil, t.TempDir())
	session := &surface.Session{ID: "bridge", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Transcript: path}
	if model, err := claude.Model(context.Background(), session, ""); err != nil || model != "model-new" {
		t.Fatalf("model=%q err=%v", model, err)
	}
	info, err := os.Stat(path)
	if err != nil {
		t.Fatal(err)
	}
	initialClaudeObservationBytes = info.Size() - int64(len(older)) + 3
	if model, err := claude.Model(context.Background(), session, ""); err != nil || model != "model-new" {
		t.Fatalf("bounded model=%q err=%v", model, err)
	}
	initialClaudeObservationBytes = int64(len(later)+len(partial)) + 4
	if model, err := claude.Model(context.Background(), session, ""); err == nil {
		t.Fatalf("model outside the observation tail was returned: %q", model)
	}
}

func TestAPeerTurnIsTheDeliveryClaudeNamesInItsOrigin(t *testing.T) {
	shrinkClaudeObservationWindow(t)
	peer := `{"type":"user","uuid":"claude-own","origin":{"kind":"peer","msg_id":"delivery-uuid","from":"uds:/tmp/cc-socks/1.sock"},"message":{"content":"Another Claude session sent a message:\n<cross-session-message from=\"uds:/tmp/cc-socks/1.sock\">\nhello\n</cross-session-message>"}}` + "\n"
	answer := `{"type":"assistant","uuid":"a1","message":{"id":"m1","model":"model-a","stop_reason":"end_turn","content":[{"type":"text","text":"answer"}]}}` + "\n"
	progress := `{"type":"assistant","uuid":"p","message":{"id":"m1","content":[{"type":"text","text":"` + strings.Repeat("x", 2000) + `"}]}}` + "\n"
	var longTurn strings.Builder
	for int64(longTurn.Len()) < 2*initialClaudeObservationBytes {
		longTurn.WriteString(progress)
	}
	working := `{"type":"user","uuid":"u0","origin":{"kind":"human"},"message":{"content":"run the build"}}` + "\n" +
		`{"type":"assistant","uuid":"a0","message":{"id":"m0","model":"model-a","stop_reason":"tool_use","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"make"}}]}}` + "\n"
	queued := `{"type":"attachment","uuid":"q1","attachment":{"type":"queued_command","prompt":"hello","origin":{"kind":"peer","msg_id":"delivery-uuid"},"source_uuid":"claude-own"}}` + "\n"
	built := `{"type":"user","uuid":"r1","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}}` + "\n" +
		`{"type":"assistant","uuid":"a1","message":{"id":"m1","model":"model-a","stop_reason":"end_turn","content":[{"type":"text","text":"built"}]}}` + "\n"
	absorbed := queued + built
	for _, tc := range []struct {
		name, transcript, input, completed string
	}{
		{"its own turn", peer + answer, "delivery-uuid", "m1"},
		{"the running turn it was queued into", working + absorbed, "u0,delivery-uuid", "m1"},
		{"the running turn it was queued into before the first read", working + queued + longTurn.String() + built, "u0,delivery-uuid", "m1"},
		{"its turn begun before the first read", peer + longTurn.String() + answer, "delivery-uuid", "m1"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			path := writeTranscript(t, tc.transcript+`{"type":"user","uuid":"u2","message":{"content":"running"}}`)
			claude := NewClaude(nil, t.TempDir())
			session := &surface.Session{ID: "bridge", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Status: surface.StatusBusy, Transcript: path}
			observation, err := claude.Observe(context.Background(), session)
			if err != nil || strings.Join(observation.InputTurnIDs, ",") != tc.input || observation.CompletedTurnID != tc.completed {
				t.Fatalf("inputs=%q completed=%q err=%v, want %q completed by %q", observation.InputTurnIDs, observation.CompletedTurnID, err, tc.input, tc.completed)
			}
		})
	}
}
