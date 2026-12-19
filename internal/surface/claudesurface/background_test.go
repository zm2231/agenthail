package claudesurface

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/zm2231/agenthail/internal/claudehost"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/claudesurface/claudetest"
	"github.com/zm2231/agenthail/internal/surface/surfacetest"
	"github.com/zm2231/agenthail/internal/testkit"
)

func TestAHostSessionReportsTheBackgroundTasksItsHostLists(t *testing.T) {
	c, fixture := hostedClaude(t)
	client := fixture.Start(t)
	id := uuid.NewString()
	fixture.Open(t, client, id)
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer cancel()
	shell := uuid.NewString()
	if _, err := client.Send(ctx, claudehost.SendRequest{SessionID: id, UUID: shell, Text: "BACKGROUND 6000"}); err != nil {
		t.Fatal(err)
	}
	watcher := uuid.NewString()
	if _, err := client.Send(ctx, claudehost.SendRequest{SessionID: id, UUID: watcher, Text: "AMBIENT 6000"}); err != nil {
		t.Fatal(err)
	}
	testkit.Eventually(t, "both turns to end on the host with both tasks running", 15*time.Second, func() bool {
		listing, err := client.List(ctx)
		if err != nil {
			t.Fatal(err)
		}
		for _, listed := range listing.Sessions {
			if listed.SessionID == id {
				return listed.State == "idle" && len(listed.Tasks) == 2
			}
		}
		return false
	})
	sess := listedSession(t, c, id)
	background := sess.BackgroundTasks
	if background == nil || len(background.Tasks) != 2 {
		t.Fatalf("background = %+v; want both tasks the host lists", background)
	}
	shellTask, watcherTask := background.Tasks[0], background.Tasks[1]
	if !background.Running || background.Source != surface.BackgroundSourceHost || background.Since.IsZero() ||
		shellTask.ID != "task-"+shell || shellTask.Kind != surface.BackgroundShell || shellTask.Description != "background shell" || shellTask.Ambient ||
		watcherTask.ID != "ambient-"+watcher || watcherTask.Kind != surface.BackgroundMonitor || !watcherTask.Ambient {
		t.Fatalf("background = %+v", background)
	}
	if sess.Status != surface.StatusIdle {
		t.Fatalf("background work is its own fact; status = %s", sess.Status)
	}
	testkit.Eventually(t, "the tasks to end", 15*time.Second, func() bool {
		return listedSession(t, c, id).BackgroundTasks == nil
	})
}

func TestAHostSessionWhoseTaskEndedIsNotDoneUntilTheTurnThatReportsItRuns(t *testing.T) {
	release := filepath.Join(t.TempDir(), "notify")
	t.Setenv("FAKE_CLAUDE_NOTIFY_RELEASE", release)
	c, fixture := hostedClaude(t)
	client := fixture.Start(t)
	id := uuid.NewString()
	fixture.Open(t, client, id)
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()
	if _, err := client.Send(ctx, claudehost.SendRequest{SessionID: id, UUID: uuid.NewString(), Text: "BACKGROUND 200"}); err != nil {
		t.Fatal(err)
	}
	testkit.Eventually(t, "the task to end on the host", 15*time.Second, func() bool {
		listing, err := client.List(ctx)
		if err != nil {
			t.Fatal(err)
		}
		for _, listed := range listing.Sessions {
			if listed.SessionID == id {
				return listed.State == "idle" && len(listed.Tasks) == 0 && listed.TaskTurnOwed
			}
		}
		return false
	})
	sess := listedSession(t, c, id)
	observation, err := c.Observe(ctx, sess)
	if err != nil {
		t.Fatal(err)
	}
	if observation.Status != surface.StatusIdle || !surface.BackgroundRunning(observation.BackgroundTasks) {
		t.Fatalf("between the task ending and the turn that reports it: status=%s background=%+v", observation.Status, observation.BackgroundTasks)
	}
	ended := observation.CompletedTurnID
	if err := os.WriteFile(release, nil, 0o600); err != nil {
		t.Fatal(err)
	}
	testkit.Eventually(t, "the turn that reports the task to finish the work", 15*time.Second, func() bool {
		observation, err := c.Observe(ctx, listedSession(t, c, id))
		if err != nil {
			t.Fatal(err)
		}
		return observation.CompletedTurnID != ended && observation.ActiveTurnID == "" && !surface.BackgroundRunning(observation.BackgroundTasks)
	})
}

func backgroundTranscript(t *testing.T, lines ...any) string {
	t.Helper()
	var data []byte
	for _, line := range lines {
		encoded, err := json.Marshal(line)
		if err != nil {
			t.Fatal(err)
		}
		data = append(append(data, encoded...), '\n')
	}
	return writeTranscript(t, string(data))
}

func backgroundCall(at time.Time, id, name string, input map[string]any) map[string]any {
	return map[string]any{"type": "assistant", "timestamp": at.Format(time.RFC3339Nano), "message": map[string]any{"role": "assistant", "content": []any{map[string]any{"type": "tool_use", "id": id, "name": name, "input": input}}}}
}

func backgroundResult(at time.Time, id string, result map[string]any) map[string]any {
	return map[string]any{"type": "user", "timestamp": at.Format(time.RFC3339Nano), "message": map[string]any{"role": "user", "content": []any{map[string]any{"type": "tool_result", "tool_use_id": id, "content": "started"}}}, "toolUseResult": result}
}

func backgroundNotification(at time.Time, task string) map[string]any {
	return map[string]any{"type": "queue-operation", "operation": "enqueue", "timestamp": at.Format(time.RFC3339Nano), "content": fmt.Sprintf("<task-notification>\n<task-id>%s</task-id>\n<status>completed</status>\n</task-notification>", task)}
}

func terminalBackground(t *testing.T, status string, lines ...any) (*Claude, *surface.Session, string) {
	t.Helper()
	fixture := claudetest.New(t)
	fixture.RecordStatus("conversation-test", fixture.Home, "", status, "", time.Now().Add(-time.Second))
	path := backgroundTranscript(t, lines...)
	return NewClaude(nil, fixture.Home), &surface.Session{ID: "conversation-test", Surface: surface.KindClaude, PID: fixture.PID, Transcript: path}, path
}

func TestATerminalSessionsBackgroundTasksComeFromItsTranscript(t *testing.T) {
	now := time.Now().UTC().Add(time.Second)
	c, sess, path := terminalBackground(t, "shell",
		backgroundCall(now, "call-shell", "Bash", map[string]any{"command": "go test ./...", "description": "Run the tests", "run_in_background": true}),
		backgroundResult(now, "call-shell", map[string]any{"backgroundTaskId": "b-shell"}),
		backgroundCall(now, "call-fg", "Bash", map[string]any{"command": "ls"}),
		backgroundResult(now, "call-fg", map[string]any{"stdout": "x"}),
		backgroundCall(now, "call-sync-agent", "Agent", map[string]any{"description": "Answer inline"}),
		backgroundResult(now, "call-sync-agent", map[string]any{"status": "completed", "agentId": "a-sync"}),
		backgroundCall(now.Add(500*time.Millisecond), "call-moved", "Bash", map[string]any{"command": "make build", "description": "Build"}),
		backgroundResult(now.Add(500*time.Millisecond), "call-moved", map[string]any{"backgroundTaskId": "b-moved"}),
		backgroundCall(now.Add(time.Second), "call-agent", "Agent", map[string]any{"description": "Review the diff", "subagent_type": "reviewer"}),
		backgroundResult(now.Add(time.Second), "call-agent", map[string]any{"isAsync": true, "agentId": "a-review"}),
		backgroundCall(now.Add(2*time.Second), "call-monitor", "Monitor", map[string]any{"description": "Watch CI"}),
		backgroundResult(now.Add(2*time.Second), "call-monitor", map[string]any{"taskId": "m-ci"}),
		backgroundCall(now.Add(3*time.Second), "call-done", "Bash", map[string]any{"command": "sleep 1", "run_in_background": true}),
		backgroundResult(now.Add(3*time.Second), "call-done", map[string]any{"backgroundTaskId": "b-done"}),
		backgroundNotification(now.Add(4*time.Second), "b-done"),
	)
	background := c.claudeBackground(context.Background(), sess)
	if background == nil || !background.Running || background.Source != surface.BackgroundSourceTranscript || !background.Since.Equal(now) || len(background.Tasks) != 4 {
		t.Fatalf("background = %+v", background)
	}
	want := []surface.BackgroundTask{
		{ID: "b-shell", Kind: surface.BackgroundShell, Description: "Run the tests", Since: now},
		{ID: "b-moved", Kind: surface.BackgroundShell, Description: "Build", Since: now.Add(500 * time.Millisecond)},
		{ID: "a-review", Kind: surface.BackgroundAgent, Description: "Review the diff", Since: now.Add(time.Second)},
		{ID: "m-ci", Kind: surface.BackgroundMonitor, Description: "Watch CI", Since: now.Add(2 * time.Second)},
	}
	for i := range want {
		if got := background.Tasks[i]; got.ID != want[i].ID || got.Kind != want[i].Kind || got.Description != want[i].Description || !got.Since.Equal(want[i].Since) {
			t.Fatalf("task %d = %+v, want %+v", i, got, want[i])
		}
	}
	surfacetest.AppendTranscript(t, path, mustJSON(t, backgroundCall(now.Add(5*time.Second), "call-stop", "TaskStop", map[string]any{"task_id": "m-ci"}))+"\n"+
		mustJSON(t, backgroundNotification(now.Add(6*time.Second), "a-review"))+"\n"+
		mustJSON(t, backgroundNotification(now.Add(6*time.Second), "b-moved"))+"\n"+
		mustJSON(t, map[string]any{"type": "attachment", "attachment": map[string]any{"type": "queued_command", "prompt": "<task-notification>\n<task-id>b-shell</task-id>\n</task-notification>"}})+"\n")
	if background := c.claudeBackground(context.Background(), sess); background != nil && len(background.Tasks) > 0 {
		t.Fatalf("every task ended: %+v", background)
	}
}

func TestATerminalSessionsShellTasksCountOnlyWhileClaudeSaysAShellRuns(t *testing.T) {
	now := time.Now().UTC().Add(time.Second)
	lines := []any{
		backgroundCall(now, "call-shell", "Bash", map[string]any{"command": "sleep 60", "run_in_background": true}),
		backgroundResult(now, "call-shell", map[string]any{"backgroundTaskId": "b-shell"}),
	}
	c, sess, _ := terminalBackground(t, "idle", lines...)
	if background := c.claudeBackground(context.Background(), sess); background != nil {
		t.Fatalf("Claude reports no shell running: %+v", background)
	}
	c, sess, _ = terminalBackground(t, "shell")
	background := c.claudeBackground(context.Background(), sess)
	if background == nil || !background.Running || background.Source != surface.BackgroundSourceStatus || len(background.Tasks) != 0 || background.Since.IsZero() {
		t.Fatalf("a shell Claude reports but the transcript does not name still runs: %+v", background)
	}
}

func TestATerminalSessionIgnoresTasksStartedBeforeItsProcess(t *testing.T) {
	before := time.Now().UTC().Add(-time.Hour)
	c, sess, _ := terminalBackground(t, "shell",
		backgroundCall(before, "call-old", "Agent", map[string]any{"description": "From an earlier process", "run_in_background": true}),
		backgroundResult(before, "call-old", map[string]any{"isAsync": true, "agentId": "a-old"}),
	)
	background := c.claudeBackground(context.Background(), sess)
	if background == nil || background.Source != surface.BackgroundSourceStatus || len(background.Tasks) != 0 {
		t.Fatalf("background = %+v", background)
	}
}

func mustJSON(t *testing.T, value any) string {
	t.Helper()
	data, err := json.Marshal(value)
	if err != nil {
		t.Fatal(err)
	}
	return string(data)
}
