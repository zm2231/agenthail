package codexsurface

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/gorilla/websocket"
	"github.com/zm2231/agenthail/internal/codextest"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/surfacetest"
)

func TestCodexCatalogSweepListsEveryStoredThreadAndSkipsInternalThreads(t *testing.T) {
	const (
		loadedID    = "019f004a-0000-7000-8000-0000000000a1"
		olderID     = "019f004a-0000-7000-8000-0000000000a2"
		ephemeralID = "019f004a-0000-7000-8000-0000000000a3"
		reviewID    = "019f004a-0000-7000-8000-0000000000a4"
		spawnedID   = "019f004a-0000-7000-8000-0000000000a5"
		// Codex lists only interactive sources under the configured model
		// provider unless asked for more.
		otherProviderID = "019f004a-0000-7000-8000-0000000000a6"
	)
	requested := func(kinds any, kind string) bool {
		values, _ := kinds.([]any)
		for _, value := range values {
			if value == kind {
				return true
			}
		}
		return false
	}
	thread := func(id string, status string, extra map[string]any) map[string]any {
		value := map[string]any{"id": id, "name": id, "source": "vscode", "status": map[string]any{"type": status}, "recencyAt": float64(1792300000)}
		for key, field := range extra {
			value[key] = field
		}
		return value
	}
	startManagedCodex(t, func(method string, params map[string]any) map[string]any {
		switch method {
		case "thread/loaded/list":
			return map[string]any{"data": []any{loadedID}}
		case "thread/read":
			return map[string]any{"thread": thread(loadedID, "active", nil)}
		case "thread/list":
			if params["cursor"] == nil {
				return map[string]any{"data": []any{
					thread(ephemeralID, "notLoaded", map[string]any{"ephemeral": true}),
					thread(reviewID, "notLoaded", map[string]any{"source": map[string]any{"subAgent": "review"}}),
				}, "nextCursor": "page-2"}
			}
			page := []any{thread(olderID, "notLoaded", nil)}
			if requested(params["sourceKinds"], "subAgentThreadSpawn") {
				page = append(page, thread(spawnedID, "notLoaded", map[string]any{"source": map[string]any{"subAgent": map[string]any{"thread_spawn": map[string]any{"parent_thread_id": olderID, "depth": 1}}}}))
			}
			if providers, _ := params["modelProviders"].([]any); providers != nil && len(providers) == 0 {
				page = append(page, thread(otherProviderID, "notLoaded", nil))
			}
			return map[string]any{"data": page}
		}
		return nil
	})
	codex := isolatedManagedRuntime(t)
	sessions, complete, err := codex.CatalogList(context.Background())
	if err != nil || !complete {
		t.Fatalf("sweep complete=%v err=%v", complete, err)
	}
	byID := map[string]surface.Session{}
	for _, session := range sessions {
		byID[session.ID] = session
	}
	if len(byID) != 4 || byID[otherProviderID].ID == "" || byID[loadedID].Status != surface.StatusBusy || byID[olderID].ID == "" || byID[spawnedID].Subagent == nil || byID[spawnedID].Subagent.ParentID != olderID {
		t.Fatalf("swept sessions=%+v", byID)
	}
	if _, complete, err := codex.CatalogList(context.Background()); err != nil || complete {
		t.Fatalf("pass between sweeps complete=%v err=%v", complete, err)
	}
}

func TestCodexCatalogSweepWithAnUnreadableLoadedThreadIsIncomplete(t *testing.T) {
	const (
		readableID   = "019f004a-0000-7000-8000-0000000000b1"
		unreadableID = "019f004a-0000-7000-8000-0000000000b2"
	)
	startManagedCodex(t, func(method string, params map[string]any) map[string]any {
		switch method {
		case "thread/loaded/list":
			return map[string]any{"data": []any{readableID, unreadableID}}
		case "thread/read":
			if params["threadId"] == unreadableID {
				return map[string]any{"error": map[string]any{"code": -32603, "message": "synthetic read failure"}}
			}
			return map[string]any{"thread": map[string]any{"id": readableID, "name": "readable", "source": "vscode", "status": map[string]any{"type": "idle"}}}
		case "thread/list":
			return map[string]any{"data": []any{}}
		}
		return nil
	})
	codex := isolatedManagedRuntime(t)
	if _, complete, err := codex.CatalogList(context.Background()); complete {
		t.Fatalf("sweep with an unreadable loaded thread complete=%v err=%v", complete, err)
	}
}

func TestCodexSearchFallsBackToManagedRuntime(t *testing.T) {
	home := startManagedCodex(t, managedDiscovery).Home
	logPath := filepath.Join(home, "managed-runtime.log")
	installStandaloneCodex(t, home, "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$AGENTHAIL_TEST_LOG\"\nexit 1\n")
	t.Setenv("AGENTHAIL_TEST_LOG", logPath)
	upgrader := websocket.Upgrader{}
	var server *httptest.Server
	handler := http.NewServeMux()
	handler.HandleFunc("/json", func(w http.ResponseWriter, _ *http.Request) {
		json.NewEncoder(w).Encode([]map[string]any{{"type": "node", "webSocketDebuggerUrl": "ws" + strings.TrimPrefix(server.URL, "http") + "/ws"}})
	})
	handler.HandleFunc("/ws", func(w http.ResponseWriter, r *http.Request) {
		connection, err := upgrader.Upgrade(w, r, nil)
		if err != nil {
			return
		}
		defer connection.Close()
		for {
			var request map[string]any
			if connection.ReadJSON(&request) != nil {
				return
			}
			params, _ := request["params"].(map[string]any)
			expression, _ := params["expression"].(string)
			value := ""
			switch {
			case strings.Contains(expression, "process._getActiveHandles"):
				value = "already"
			case strings.Contains(expression, `"thread/loaded/list"`):
				value = `{"result":{"data":[]}}`
			case strings.Contains(expression, `"thread/search"`):
				value = `{"error":{"code":-32601,"message":"method not found"}}`
			}
			_ = connection.WriteJSON(map[string]any{"id": request["id"], "result": map[string]any{"result": map[string]any{"value": value}}})
		}
	})
	server = httptest.NewServer(handler)
	defer server.Close()
	codex := surfacetest.InDaemon(NewCodex(""))
	codex.desktopURL = server.URL
	results, err := codex.SearchSessions(context.Background(), "managed", 10, nil)
	if err != nil || len(results) != 1 || results[0].Session.Transport != codexTransportManaged {
		t.Fatalf("results=%+v err=%v", results, err)
	}
	if output, _ := os.ReadFile(logPath); len(output) != 0 {
		t.Fatalf("history search bootstrapped managed runtime: %s", output)
	}
}

func TestCodexRejectsMutationsForPlainTerminalSession(t *testing.T) {
	codex := surfacetest.InDaemon(NewCodex("http://127.0.0.1:1"))
	session := &surface.Session{ID: "thread", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Source: "cli", Transport: codexTransportReadOnly}
	_, err := codex.Send(context.Background(), session, "do not deliver")
	if !surface.IsDeliveryUnavailable(err) || surface.IsDeliveryOutcomeUnknown(err) {
		t.Fatalf("err=%v", err)
	}
}

func TestReadOnlySessionCoversLegacyRowsWithoutBlockingDesktop(t *testing.T) {
	legacy := &surface.Session{Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusIdle}
	unclassifiedDesktopSource := &surface.Session{Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusIdle, Source: "vscode"}
	desktop := &surface.Session{Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexAppServer, Status: surface.SessionStatus("notLoaded"), Source: "vscode", Transport: "managed"}
	if !surface.IsReadOnlySession(legacy) {
		t.Fatal("legacy unloaded session was writable")
	}
	if !surface.IsReadOnlySession(unclassifiedDesktopSource) {
		t.Fatal("blank transport was writable")
	}
	if surface.IsReadOnlySession(desktop) {
		t.Fatal("Desktop session was read only")
	}
	unbridgedDesktop := &surface.Session{Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusIdle, Source: "vscode", Transport: "readOnly"}
	if reason := surface.ReadOnlySessionReason(unbridgedDesktop); !strings.Contains(reason, "agenthail launch codex") {
		t.Fatalf("reason=%q", reason)
	}
}

func TestCodexManagedRuntimeStatusReportsDurability(t *testing.T) {
	for _, test := range []struct {
		name, backend, supervisor, xpc string
		durable, remediation           bool
	}{
		{name: "unsupervised pid backend", backend: "pid", remediation: true},
		{name: "homebrew-supervised pid backend", backend: "pid", supervisor: "homebrew", durable: true},
		{name: "systemd-supervised pid backend", backend: "pid", supervisor: "systemd", durable: true},
		{name: "launchd-supervised pid backend", backend: "pid", xpc: "com.agenthail.daemon", durable: true},
		{name: "unknown supervisor", backend: "pid", supervisor: "unknown"},
		{name: "launchd backend", backend: "launchd", durable: true},
	} {
		t.Run(test.name, func(t *testing.T) {
			home := t.TempDir()
			t.Setenv("CODEX_HOME", home)
			isolateCodexInstalls(t, false)
			installStandaloneCodex(t, home, "#!/bin/sh\n[ \"$1 $2 $3\" = \"app-server daemon version\" ] || exit 2\nprintf '%s\\n' '{\"status\":\"running\",\"backend\":\""+test.backend+"\",\"socketPath\":\"/tmp/codex.sock\"}'\n")
			t.Setenv("AGENTHAIL_DAEMON_SUPERVISOR", test.supervisor)
			t.Setenv("XPC_SERVICE_NAME", test.xpc)
			status := isolatedManagedRuntime(t).RuntimeStatus(context.Background())
			if !status.Reachable || status.Durable != test.durable || status.Backend != test.backend {
				t.Fatalf("status=%+v", status)
			}
			if test.remediation {
				if status.Problem != surface.RuntimeUnsupervised || !strings.Contains(status.Remediation, "agenthail daemon install") {
					t.Fatalf("status=%+v", status)
				}
			} else if test.durable && (status.Detail != "" || status.Remediation != "") {
				t.Fatalf("supervised status carries degraded detail: %+v", status)
			}
		})
	}
}

func TestCodexRuntimeStatusPrefersReachableDesktopBridge(t *testing.T) {
	status := surfacetest.InDaemon(NewCodex(startRendererDesktopBridge(t))).RuntimeStatus(context.Background())
	if !status.Reachable || !status.Durable || status.Backend != "desktop" || status.Name != "Codex Desktop bridge" {
		t.Fatalf("status=%+v", status)
	}
	if status.Detail == "" {
		t.Fatalf("status=%+v", status)
	}
}

func TestCodexEnsureRuntimeNamesMissingCodex(t *testing.T) {
	t.Setenv("CODEX_HOME", t.TempDir())
	isolateCodexInstalls(t, false)
	err := surfacetest.InDaemon(NewCodex("")).EnsureRuntime(context.Background())
	if !errors.Is(err, ErrCodexMissing) || !strings.Contains(err.Error(), CodexInstallCommand) {
		t.Fatalf("err=%v", err)
	}
}

func isolatedManagedRuntime(t *testing.T) *Codex {
	t.Helper()
	server := httptest.NewServer(http.NotFoundHandler())
	server.Close()
	codex := surfacetest.InDaemon(NewCodex(server.URL))
	codex.managed = true
	return codex
}

const managedThreadID = "019f004a-0000-7000-8000-00000000beef"

func startManagedCodex(t *testing.T, respond codextest.Responder) *codextest.Daemon {
	t.Helper()
	return codextest.Start(t, respond)
}

func managedDiscovery(method string, _ map[string]any) map[string]any {
	thread := map[string]any{"id": managedThreadID, "name": "managed", "source": "agenthail", "status": map[string]any{"type": "idle"}}
	switch method {
	case "thread/loaded/list":
		return map[string]any{"data": []any{managedThreadID}}
	case "thread/read":
		return map[string]any{"thread": thread}
	case "thread/search", "thread/search/stream":
		return map[string]any{"data": []any{map[string]any{"thread": thread}}}
	}
	return nil
}

func managedSession() *surface.Session {
	return &surface.Session{ID: "thread", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexAppServer, Source: "agenthail", Transport: codexTransportManaged}
}

func TestCodexResolveIDKeepsManagedLoadedSessionWritable(t *testing.T) {
	startManagedCodex(t, managedDiscovery)
	session, err := isolatedManagedRuntime(t).Resolve(context.Background(), managedThreadID)
	if err != nil || session == nil || session.ID != managedThreadID || session.Transport != codexTransportManaged {
		t.Fatalf("session=%+v err=%v", session, err)
	}
}

func TestPrepareManagedTerminalSessionUsesProviderThreadIdentity(t *testing.T) {
	fake := startManagedCodex(t, func(method string, _ map[string]any) map[string]any {
		if method == "thread/start" {
			return map[string]any{"cwd": "/tmp/project", "thread": map[string]any{"id": "thread-new", "source": "appServer"}}
		}
		return nil
	})
	session, err := isolatedManagedRuntime(t).PrepareManagedTerminalSession(context.Background(), "/tmp/project", "gpt-5.6-sol")
	if err != nil {
		t.Fatal(err)
	}
	if session.ID != "thread-new" || session.Surface != surface.KindCodex || session.Transport != codexTransportManaged || session.Cwd != "/tmp/project" {
		t.Fatalf("session=%+v", session)
	}
	if starts := fake.Calls("thread/start"); len(starts) != 1 || len(fake.Calls("turn/start")) != 0 {
		t.Fatalf("methods=%v", fake.Methods())
	} else if params := starts[0]; params["threadSource"] != "agenthail-terminal" || params["serviceName"] != "agenthail" || params["cwd"] != "/tmp/project" || params["model"] != "gpt-5.6-sol" {
		t.Fatalf("thread params=%v", params)
	}
}

func managedTurn(id, status string, items ...map[string]any) map[string]any {
	turn := map[string]any{"id": id, "status": status}
	if len(items) > 0 {
		values := make([]any, len(items))
		for index, item := range items {
			values[index] = item
		}
		turn["items"] = values
	}
	return map[string]any{"thread": map[string]any{"id": "thread", "turns": []any{turn}}}
}

func agentMessage(id, phase, text string) map[string]any {
	return map[string]any{"id": id, "type": "agentMessage", "phase": phase, "text": text}
}

// managedThreadReads answers each read of the thread, thread/read or
// thread/turns/list, with reads in order, repeating the last.
func managedThreadReads(reads ...map[string]any) func(string, map[string]any) map[string]any {
	var mu sync.Mutex
	index := 0
	return func(method string, params map[string]any) map[string]any {
		if method != "thread/read" && method != "thread/turns/list" {
			return nil
		}
		mu.Lock()
		defer mu.Unlock()
		read := reads[min(index, len(reads)-1)]
		index++
		return managedReadAnswer(method, params, read)
	}
}

// managedReadAnswer answers a read of the thread from a thread/read result,
// paging its turns newest first for thread/turns/list.
func managedReadAnswer(method string, params map[string]any, read map[string]any) map[string]any {
	if method != "thread/turns/list" {
		return read
	}
	thread, _ := read["thread"].(map[string]any)
	turns, _ := thread["turns"].([]any)
	limit := len(turns)
	if value, ok := params["limit"].(float64); ok && int(value) < limit {
		limit = int(value)
	}
	page := make([]any, 0, limit)
	for index := len(turns) - 1; index >= 0 && len(page) < limit; index-- {
		page = append(page, turns[index])
	}
	return map[string]any{"data": page}
}

func TestCodexManagedStreamEmitsAuthoritativeTurnEvents(t *testing.T) {
	for _, test := range []struct {
		name   string
		turnID string
		reads  []map[string]any
		check  func(*testing.T, []surface.StreamEvent, error)
	}{
		{
			name:   "completed target emits only the latest final answer",
			turnID: "done",
			reads: []map[string]any{
				managedTurn("done", "completed", agentMessage("interim", "commentary", "checking"), agentMessage("final", "final_answer", "finish"), agentMessage("final", "final_answer", "finished")),
			},
			check: func(t *testing.T, events []surface.StreamEvent, err error) {
				if err != nil || len(events) != 2 || events[0].Text != "finished" || !events[0].Final || events[1].Kind != "done" {
					t.Fatalf("err=%v events=%+v", err, events)
				}
			},
		},
		{
			name:   "growing final_answer phase stays partial until the turn ends",
			turnID: "new",
			reads: []map[string]any{
				managedTurn("new", "inProgress", agentMessage("answer", "final_answer", "hel")),
				managedTurn("new", "inProgress", agentMessage("answer", "final_answer", "hello")),
				managedTurn("new", "completed", agentMessage("answer", "final_answer", "hello")),
			},
			check: func(t *testing.T, events []surface.StreamEvent, err error) {
				if err != nil || len(events) != 4 || events[0].Text != "hel" || events[0].Final || events[1].Text != "hello" || events[1].Final || events[1].Operation != "upsert" || events[2].Text != "hello" || !events[2].Final || events[3].Kind != "done" {
					t.Fatalf("err=%v events=%+v", err, events)
				}
			},
		},
		{
			name:   "turn listed interrupted with no completedAt while it starts is followed to its end",
			turnID: "new",
			reads: []map[string]any{
				managedTurn("new", "interrupted"),
				managedTurn("new", "completed", agentMessage("answer", "final_answer", "done")),
			},
			check: func(t *testing.T, events []surface.StreamEvent, err error) {
				if err != nil || len(events) != 2 || events[0].Text != "done" || !events[0].Final || events[1].Kind != "done" {
					t.Fatalf("err=%v events=%+v", err, events)
				}
			},
		},
		{
			name:   "failed turn reports an error and no final answer",
			turnID: "failed",
			reads: []map[string]any{
				managedTurn("failed", "failed", agentMessage("answer", "final_answer", "not success")),
			},
			check: func(t *testing.T, events []surface.StreamEvent, err error) {
				if err == nil || len(events) != 0 {
					t.Fatalf("err=%v events=%+v", err, events)
				}
			},
		},
	} {
		t.Run(test.name, func(t *testing.T) {
			startManagedCodex(t, managedThreadReads(test.reads...))
			var events []surface.StreamEvent
			err := isolatedManagedRuntime(t).Stream(context.Background(), managedSession(), test.turnID, func(event surface.StreamEvent) {
				if event.Kind == "commands" {
					return
				}
				events = append(events, event)
			}, 2*time.Second)
			test.check(t, events, err)
		})
	}
}

func TestAManagedStreamWindowThatHasAlreadyRunOutStillReadsOnce(t *testing.T) {
	startManagedCodex(t, managedThreadReads(managedTurn("turn-1", "inProgress", agentMessage("answer", "", "hello"))))
	var texts []string
	err := isolatedManagedRuntime(t).Stream(context.Background(), managedSession(), "turn-1", func(event surface.StreamEvent) {
		texts = append(texts, event.Text)
	}, 0)
	if !errors.Is(err, surface.ErrStreamWindow) || len(texts) != 1 || texts[0] != "hello" {
		t.Fatalf("err=%v texts=%q", err, texts)
	}
}

func managedRolloutSession(t *testing.T, records ...string) *surface.Session {
	t.Helper()
	session := managedSession()
	session.Transcript = filepath.Join(t.TempDir(), "rollout.jsonl")
	surfacetest.WriteTestTranscript(t, session.Transcript, records...)
	return session
}

func streamManagedState(t *testing.T, codex *Codex, fake *codextest.Daemon, session *surface.Session, notify func(), stop func([]surface.StreamEvent) bool) []surface.StreamEvent {
	t.Helper()
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	var mu sync.Mutex
	var events []surface.StreamEvent
	notified := false
	enough := make(chan struct{})
	resumes := len(fake.Calls("thread/resume"))
	done := make(chan error, 1)
	go func() {
		done <- codex.Stream(ctx, session, "", func(event surface.StreamEvent) {
			mu.Lock()
			defer mu.Unlock()
			if event.Kind == "commands" || !notified {
				return
			}
			events = append(events, event)
			if stop(events) {
				select {
				case <-enough:
				default:
					close(enough)
				}
			}
		}, time.Minute)
	}()
	awaitCalls(t, fake, "thread/resume", resumes+1)
	mu.Lock()
	notified = true
	mu.Unlock()
	notify()
	select {
	case <-enough:
	case err := <-done:
		t.Fatalf("stream ended early: %v", err)
	case <-time.After(5 * time.Second):
		mu.Lock()
		defer mu.Unlock()
		t.Fatalf("events=%+v", events)
	}
	cancel()
	<-done
	mu.Lock()
	defer mu.Unlock()
	return slices.Clone(events)
}

func TestCodexManagedStreamForwardsGoalAndContextNotificationsForItsThread(t *testing.T) {
	fake := startManagedCodex(t, nil)
	fake.AddThread(codextest.Thread{ID: "thread"})
	fake.Load("thread")
	session := managedRolloutSession(t, `{"type":"session_meta","payload":{"id":"thread"}}`)
	session.TranscriptOffsetSet = true
	events := streamManagedState(t, isolatedManagedRuntime(t), fake, session, func() {
		fake.Notify("thread/goal/cleared", map[string]any{"threadId": "other"})
		fake.Notify("thread/goal/cleared", map[string]any{"threadId": "thread"})
		fake.Notify("thread/tokenUsage/updated", map[string]any{
			"threadId": "thread",
			"tokenUsage": map[string]any{
				"last":               map[string]any{"inputTokens": float64(90000), "cachedInputTokens": float64(80000), "outputTokens": float64(1000), "reasoningOutputTokens": float64(200), "totalTokens": float64(91000)},
				"total":              map[string]any{"totalTokens": float64(1000000)},
				"modelContextWindow": float64(258400),
			},
		})
		fake.Notify("item/started", map[string]any{"threadId": "thread", "item": map[string]any{"type": "contextCompaction"}})
		fake.Notify("item/completed", map[string]any{"threadId": "thread", "item": map[string]any{"type": "contextCompaction"}})
	}, func(events []surface.StreamEvent) bool { return len(events) >= 4 })
	if len(events) != 4 {
		t.Fatalf("events=%+v", events)
	}
	goal, usage, started, completed := events[0], events[1], events[2], events[3]
	if goal.Kind != "goal" || goal.Operation != "replace" || goal.Goal != nil {
		t.Fatalf("goal=%+v", goal)
	}
	if usage.Kind != "context" || usage.Context == nil || usage.Context.UsedTokens != 91000 || usage.Context.ContextWindow != 258400 || usage.Context.CumulativeTokens != 1000000 {
		t.Fatalf("usage=%+v", usage)
	}
	if started.Context == nil || !started.Context.Compacting || completed.Context == nil || completed.Context.Compacting {
		t.Fatalf("compaction started=%+v completed=%+v", started, completed)
	}
}

func TestCodexManagedStreamForwardsQueueChangesForItsThread(t *testing.T) {
	fake := startManagedCodex(t, nil)
	fake.AddThread(codextest.Thread{ID: "thread"})
	fake.Load("thread")
	session := managedRolloutSession(t, `{"type":"session_meta","payload":{"id":"thread"}}`)
	session.TranscriptOffsetSet = true
	events := streamManagedState(t, isolatedManagedRuntime(t), fake, session, func() {
		fake.Notify("thread/queue/changed", map[string]any{"threadId": "other"})
		fake.Notify("thread/queue/changed", map[string]any{"threadId": "thread"})
		fake.Notify("thread/goal/cleared", map[string]any{"threadId": "thread"})
	}, func(events []surface.StreamEvent) bool { return len(events) >= 2 })
	if len(events) != 2 || events[0].Kind != surface.StreamKindNativeQueue || events[1].Kind != "goal" {
		t.Fatalf("events=%+v, want one queue change for the thread, then its goal", events)
	}
}

func TestCodexManagedInterruptTargetsOnlyTheConfirmedTurn(t *testing.T) {
	running := map[string]any{"id": "turn-a", "status": map[string]any{"type": "inProgress"}}
	for _, test := range []struct {
		name      string
		listed    []map[string]any
		interrupt bool
	}{
		{name: "replacement turn is never interrupted", listed: []map[string]any{{"id": "turn-b", "status": map[string]any{"type": "inProgress"}}}},
		{name: "confirmed turn is interrupted", listed: []map[string]any{running}, interrupt: true},
		{name: "confirmed turn is interrupted once it is listed after the turn before it", listed: []map[string]any{{"id": "turn-z", "status": "completed", "completedAt": 1}, running}, interrupt: true},
	} {
		t.Run(test.name, func(t *testing.T) {
			var lists atomic.Int32
			fake := startManagedCodex(t, func(method string, _ map[string]any) map[string]any {
				switch method {
				case "thread/resume":
					return map[string]any{"thread": map[string]any{"id": "thread"}}
				case "thread/turns/list":
					listed := test.listed[min(int(lists.Add(1))-1, len(test.listed)-1)]
					return map[string]any{"data": []any{listed}}
				case "turn/interrupt":
					return map[string]any{}
				}
				return nil
			})
			fake.AddThread(codextest.Thread{ID: "thread", Originator: "agenthail"})
			err := isolatedManagedRuntime(t).InterruptTurn(context.Background(), managedSession(), "turn-a")
			interrupts := fake.Calls("turn/interrupt")
			if !test.interrupt {
				if err == nil || len(interrupts) != 0 {
					t.Fatalf("err=%v interrupts=%v", err, interrupts)
				}
				return
			}
			if err != nil || len(interrupts) != 1 || interrupts[0]["threadId"] != "thread" || interrupts[0]["turnId"] != "turn-a" {
				t.Fatalf("err=%v interrupts=%v", err, interrupts)
			}
		})
	}
}

func TestCodexManagedSendEncodesTurnOptionsWithoutSessionSettings(t *testing.T) {
	fake := startManagedCodex(t, func(method string, _ map[string]any) map[string]any {
		switch method {
		case "thread/resume":
			return map[string]any{"thread": map[string]any{"id": "thread"}}
		case "thread/read":
			return map[string]any{"thread": map[string]any{"model": "active-model"}}
		case "turn/start":
			return map[string]any{"turn": map[string]any{"id": "turn"}}
		}
		return nil
	})
	fake.AddThread(codextest.Thread{ID: "thread", Originator: "agenthail"})
	options := surface.TurnOptions{ServiceTier: "fast", OutputSchema: json.RawMessage(`{"type":"object"}`)}
	sent, err := isolatedManagedRuntime(t).SendWithOptions(context.Background(), managedSession(), "hello", surface.SendOptions{TurnOptions: options})
	if err != nil || sent == nil || !sent.Accepted || sent.UUID != "turn" {
		t.Fatalf("sent=%+v err=%v", sent, err)
	}
	starts := fake.Calls("turn/start")
	if len(starts) != 1 {
		t.Fatalf("methods=%v", fake.Methods())
	}
	params := starts[0]
	if params["threadId"] != "thread" || params["serviceTierForTurn"] != "fast" || params["effort"] != nil || params["collaborationMode"] != nil {
		t.Fatal(params)
	}
	if schema, _ := params["outputSchema"].(map[string]any); schema["type"] != "object" {
		t.Fatalf("schema was not sent as JSON: %#v", params["outputSchema"])
	}
}

func TestCodexManagedObserveMapsTurnsToObservation(t *testing.T) {
	type turn struct {
		id, status string
		items      []any
	}
	user := func(text string) any { return map[string]any{"type": "userMessage", "text": text} }
	agent := func(text string) any { return map[string]any{"type": "agentMessage", "text": text} }
	for _, test := range []struct {
		name   string
		turns  []turn // newest first, as thread/turns/list returns them
		inline bool   // items embedded in thread/turns/list instead of fetched per turn
		check  func(*testing.T, *surface.TurnObservation)
	}{
		{
			name:  "active turn and latest completed reply",
			turns: []turn{{"running", "inProgress", []any{user("two"), agent("partial")}}, {"done", "completed", []any{user("one"), agent("same")}}},
			check: func(t *testing.T, observation *surface.TurnObservation) {
				if observation.Status != surface.StatusBusy || observation.ActiveTurnID != "running" || observation.CompletedTurnID != "done" || observation.Reply == nil || observation.Reply.Text != "same" {
					t.Fatalf("observation=%+v", observation)
				}
			},
		},
		{
			name:   "empty terminal turn is not the reply",
			turns:  []turn{{"empty", "completed", nil}, {"answer", "completed", []any{agent("actual reply")}}},
			inline: true,
			check: func(t *testing.T, observation *surface.TurnObservation) {
				if observation.TerminalTurnID != "empty" || observation.CompletedTurnID != "answer" || observation.Reply == nil || observation.Reply.Text != "actual reply" {
					t.Fatalf("observation=%+v", observation)
				}
			},
		},
		{
			name:  "failed turn completes with an explicit error",
			turns: []turn{{"failed", "failed", []any{agent("partial")}}},
			check: func(t *testing.T, observation *surface.TurnObservation) {
				if observation.Status != surface.StatusIdle || observation.CompletedTurnID != "failed" || observation.Reply == nil || !observation.Reply.Done || observation.Reply.Error == "" {
					t.Fatalf("observation=%+v", observation)
				}
			},
		},
		{
			name:  "system error turn is terminal",
			turns: []turn{{"broken", "systemError", nil}},
			check: func(t *testing.T, observation *surface.TurnObservation) {
				if observation.Status != surface.StatusIdle || observation.CompletedTurnID != "broken" || observation.Reply == nil || observation.Reply.Error == "" {
					t.Fatalf("observation=%+v", observation)
				}
			},
		},
	} {
		t.Run(test.name, func(t *testing.T) {
			startManagedCodex(t, func(method string, params map[string]any) map[string]any {
				switch method {
				case "thread/read":
					return map[string]any{"thread": map[string]any{"id": "thread", "status": map[string]any{"type": "active", "activeFlags": []any{}}}}
				case "thread/turns/list":
					data := make([]any, len(test.turns))
					for index, turn := range test.turns {
						entry := map[string]any{"id": turn.id, "status": map[string]any{"type": turn.status}}
						if test.inline {
							entry["items"] = turn.items
						}
						data[index] = entry
					}
					return map[string]any{"data": data}
				case "thread/items/list":
					for _, turn := range test.turns {
						if turn.id == params["turnId"] {
							data := make([]any, len(turn.items))
							for index, item := range turn.items {
								data[index] = map[string]any{"item": item}
							}
							return map[string]any{"data": data}
						}
					}
				}
				return nil
			})
			observation, err := isolatedManagedRuntime(t).Observe(context.Background(), managedSession())
			if err != nil {
				t.Fatal(err)
			}
			test.check(t, observation)
		})
	}
}

func TestCodexObserveReportsPendingApprovalAndUserInputAsWaiting(t *testing.T) {
	for _, test := range []struct {
		flags []any
		want  surface.WaitingKind
	}{
		{flags: []any{"waitingOnApproval"}, want: surface.WaitingApproval},
		{flags: []any{"waitingOnUserInput"}, want: surface.WaitingInput},
		{flags: []any{}},
	} {
		startManagedCodex(t, func(method string, _ map[string]any) map[string]any {
			switch method {
			case "thread/read":
				return map[string]any{"thread": map[string]any{"id": "thread", "status": map[string]any{"type": "active", "activeFlags": test.flags}}}
			case "thread/turns/list":
				return map[string]any{"data": []any{map[string]any{"id": "turn-1", "status": map[string]any{"type": "inProgress"}, "items": []any{}}}}
			}
			return nil
		})
		observation, err := isolatedManagedRuntime(t).Observe(context.Background(), managedSession())
		if err != nil || observation.Status != surface.StatusBusy || observation.ActiveTurnID != "turn-1" {
			t.Fatalf("flags=%v observation=%+v err=%v", test.flags, observation, err)
		}
		if test.want == "" {
			if observation.WaitingOn != nil {
				t.Fatalf("flags=%v waiting=%+v", test.flags, observation.WaitingOn)
			}
			continue
		}
		if observation.WaitingOn == nil || observation.WaitingOn.Kind != test.want || observation.WaitingOn.ID != "thread:"+string(test.want) {
			t.Fatalf("flags=%v waiting=%+v", test.flags, observation.WaitingOn)
		}
	}
}

func TestCodexSessionCarriesWaitingFromThreadStatus(t *testing.T) {
	session := codexSession(map[string]any{"id": "thread", "status": map[string]any{"type": "active", "activeFlags": []any{"waitingOnApproval"}}})
	if session.Status != surface.StatusBusy || session.WaitingOn == nil || session.WaitingOn.Kind != surface.WaitingApproval {
		t.Fatalf("session=%+v", session)
	}
	if idle := codexSession(map[string]any{"id": "thread", "status": map[string]any{"type": "idle"}}); idle.WaitingOn != nil {
		t.Fatalf("idle session=%+v", idle)
	}
}

func TestCodexManagedThreadWithNoTurnsYetReadsEmptyAndTakesItsFirstTurn(t *testing.T) {
	fake := startManagedCodex(t, func(method string, _ map[string]any) map[string]any {
		switch method {
		case "thread/read":
			return map[string]any{"thread": map[string]any{"id": "thread", "source": "vscode", "status": map[string]any{"type": "idle"}, "canAcceptDirectInput": true}}
		case "thread/resume":
			return map[string]any{"error": map[string]any{"code": float64(-32600), "message": "no rollout found for thread id thread"}}
		case "thread/turns/list":
			return map[string]any{"error": map[string]any{"code": float64(-32600), "message": "thread thread is not materialized yet; thread/turns/list is unavailable before first user message"}}
		case "turn/start":
			return map[string]any{"turn": map[string]any{"id": "first-turn"}}
		}
		return nil
	})
	fake.AddThread(codextest.Thread{ID: "thread", Originator: "agenthail"})
	codex := isolatedManagedRuntime(t)
	if observation, err := codex.Observe(context.Background(), managedSession()); err != nil || observation.ActiveTurnID != "" || observation.Reply != nil {
		t.Fatalf("observation=%+v err=%v", observation, err)
	}
	if exchanges, err := codex.Tail(context.Background(), managedSession(), 5); err != nil || len(exchanges) != 0 {
		t.Fatalf("exchanges=%+v err=%v", exchanges, err)
	}
	if batch, err := codex.ReadCompletions(context.Background(), managedSession(), ""); err != nil || len(batch.Events) != 0 {
		t.Fatalf("completions=%+v err=%v", batch, err)
	}
	sent, err := codex.Send(context.Background(), managedSession(), "hello")
	if err != nil || sent == nil || !sent.Accepted || sent.UUID != "first-turn" {
		t.Fatalf("sent=%+v err=%v methods=%v", sent, err, fake.Methods())
	}
	if starts := fake.Calls("turn/start"); len(starts) != 1 || starts[0]["threadId"] != "thread" {
		t.Fatalf("turn/start=%v", starts)
	}
}

func TestFollowingAThreadASendLoadedKeepsItsAgenthailServer(t *testing.T) {
	fake := startManagedCodex(t, nil)
	fake.AddThread(codextest.Thread{ID: managedThreadID, Originator: "agenthail", Source: "agenthail", Cwd: t.TempDir(), Turns: []codextest.Turn{{ID: "turn-1", Status: "completed", User: "start", Assistant: "started"}}})
	codex := isolatedManagedRuntime(t)
	codex.SetMCPCredentials(&everyThreadLive{})
	ctx := context.Background()
	session, err := codex.Resolve(ctx, managedThreadID)
	if err != nil {
		t.Fatal(err)
	}
	if sent, err := codex.Send(ctx, session, "hello"); err != nil || !sent.Accepted {
		t.Fatalf("sent=%+v err=%v", sent, err)
	}
	if bearer := bearerOf(map[string]any{"config": fake.LoadedConfig(managedThreadID)}); bearer != "Bearer ahs_live" {
		t.Fatalf("the send loaded the thread with %v", fake.LoadedConfig(managedThreadID))
	}
	follower, err := codex.dialManaged(ctx)
	if err != nil {
		t.Fatal(err)
	}
	defer follower.Close()
	if !codex.subscribeManagedThread(ctx, follower, managedThreadID) {
		t.Fatal("Agenthail did not follow the thread")
	}
	if bearer := bearerOf(map[string]any{"config": fake.LoadedConfig(managedThreadID)}); bearer != "Bearer ahs_live" {
		t.Fatalf("following the thread left it loaded with %v", fake.LoadedConfig(managedThreadID))
	}
}
