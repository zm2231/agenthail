package daemon

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/codextest"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/registry/registrytest"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/codexsurface"
	"github.com/zm2231/agenthail/internal/testkit"
)

// codexMoveNode is a daemon whose Codex adapter runs on its own real Codex
// app-server and home.
type codexMoveNode struct {
	*federationNode
	real  *codextest.Real
	codex *codexsurface.Codex
	cwd   string
}

func newCodexMoveNode(t *testing.T) *codexMoveNode {
	t.Helper()
	allowLoopbackHosts(t)
	real := codextest.StartReal(t, &codextest.MockModel{})
	codex := codexsurface.NewCodexIn(codexsurface.CodexHome{Codex: real.CodexHome, State: filepath.Join(real.Home, ".agenthail")}, "")
	reg, err := registry.Open(registrytest.Path(t))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = reg.Close() })
	d := newTestDaemon(t, reg, []surface.Surface{codex})
	node := &federationNode{daemon: d, reg: reg, gate: &actionGate{}}
	node.handler = d.dashboardHandler(&dashboardServer{token: dashboardTestToken})
	cwd := filepath.Join(real.Home, "work", "widget")
	if err := os.MkdirAll(cwd, 0o700); err != nil {
		t.Fatal(err)
	}
	return &codexMoveNode{federationNode: node, real: real, codex: codex, cwd: cwd}
}

func (n *codexMoveNode) rollouts(t *testing.T, threadID string) []string {
	t.Helper()
	found, err := filepath.Glob(filepath.Join(n.real.CodexHome, "sessions", "*", "*", "*", "*"+threadID+".jsonl"))
	if err != nil {
		t.Fatal(err)
	}
	return found
}

func (n *codexMoveNode) idle(t *testing.T, threadID, what string) *surface.Session {
	t.Helper()
	var session *surface.Session
	testkit.Eventually(t, what, 60*time.Second, func() bool {
		resolved, err := n.codex.Resolve(context.Background(), threadID)
		if err != nil || resolved.Status != surface.StatusIdle {
			return false
		}
		session = resolved
		return true
	})
	return session
}

func TestAnIdleCodexThreadMovesToAPairedHostAndRunsThere(t *testing.T) {
	source, target := newCodexMoveNode(t), newCodexMoveNode(t)
	elsewhere := t.TempDir()
	t.Setenv("HOME", elsewhere)
	t.Setenv("CODEX_HOME", filepath.Join(elsewhere, ".codex"))
	checkout := checkoutsIn(t, source.cwd, target.real.Home, target.federationNode)
	target.serve(t, nil)
	source.start(t, testRoots(target.server))
	record := source.pair(t, target.federationNode, "server")
	testkit.Eventually(t, "the target connected", 10*time.Second, func() bool { return source.daemon.hostConnected(record.ID) })

	ctx := context.Background()
	started, _, err := source.codex.StartSession(ctx, surface.SessionStartOptions{Message: "remember kestrel", Cwd: source.cwd})
	if err != nil {
		t.Fatal(err)
	}
	session := source.idle(t, started.ID, "the first turn to end")
	if err := source.reg.RecordObservedSession(*session); err != nil {
		t.Fatal(err)
	}
	if err := source.reg.SetAlias("builder", session.ID); err != nil {
		t.Fatal(err)
	}
	pinnedAt, err := source.reg.PinSession(session.ID, time.Now().Add(-time.Hour))
	if err != nil {
		t.Fatal(err)
	}
	before := source.rollouts(t, session.ID)
	if len(before) != 1 {
		t.Fatalf("source rollouts=%v", before)
	}
	written, err := os.ReadFile(before[0])
	if err != nil {
		t.Fatal(err)
	}

	result, err := source.daemon.moveSession(ctx, sessionMoveRequest{SessionID: session.ID, Host: "server"})
	if err != nil {
		t.Fatal(err)
	}
	if result.Move.State != registry.MoveDone || result.Alias != "builder" {
		t.Fatalf("result=%+v", result)
	}
	if owner, _ := source.reg.SessionHost(session.ID); owner != record.ID {
		t.Fatalf("source owner=%q, want %q", owner, record.ID)
	}
	if left := source.rollouts(t, session.ID); len(left) != 0 {
		t.Fatalf("the source still reads the thread at %v", left)
	}
	if sent, err := source.codex.Send(ctx, session, "on the source"); err == nil && sent.Accepted {
		t.Fatalf("the source still runs the thread it moved: %+v", sent)
	}

	moved, err := target.reg.Session(session.ID)
	if err != nil {
		t.Fatal(err)
	}
	resolved, err := filepath.EvalSymlinks(checkout)
	if err != nil {
		t.Fatal(err)
	}
	if owner, _ := target.reg.SessionHost(session.ID); owner != "" || moved.Surface != surface.KindCodex || moved.Cwd != resolved {
		t.Fatalf("target row=%+v owner=%q, want a local Codex thread in %s", moved, owner, resolved)
	}
	if alias, _ := target.reg.LookupAlias("builder"); alias != session.ID {
		t.Fatalf("target alias=%q", alias)
	}
	if kept, err := target.reg.SessionPinnedAt(session.ID); err != nil || !kept.Equal(pinnedAt) {
		t.Fatalf("the target does not keep the session's pin: %v %v", kept, err)
	}
	placed := target.rollouts(t, session.ID)
	if len(placed) != 1 {
		t.Fatalf("target rollouts=%v", placed)
	}
	if data, err := os.ReadFile(placed[0]); err != nil || !strings.HasPrefix(string(data), string(written)) {
		t.Fatalf("the target's rollout does not continue the source's: %v", err)
	}

	if sent, err := target.codex.Send(ctx, moved, "on the target"); err != nil || !sent.Accepted {
		t.Fatalf("a send on the target: %+v %v", sent, err)
	}
	target.idle(t, session.ID, "the target's turn to end")
	if data, err := os.ReadFile(placed[0]); err != nil || !strings.Contains(string(data), "on the target") {
		t.Fatalf("the target's turn is not in its rollout: %v", err)
	}
	if entries, err := os.ReadDir(elsewhere); err != nil || len(entries) != 0 {
		t.Fatalf("a daemon wrote into the process's current home: %v %v", entries, err)
	}
}

type turnWhoamiModel struct {
	mu      sync.Mutex
	calls   int
	outputs []string
}

func (m *turnWhoamiModel) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	var request struct {
		Input []struct {
			Type   string          `json:"type"`
			Output json.RawMessage `json:"output"`
		} `json:"input"`
	}
	body, _ := io.ReadAll(r.Body)
	_ = json.Unmarshal(body, &request)
	m.mu.Lock()
	m.calls++
	id := fmt.Sprintf("resp_%d", m.calls)
	answered := len(request.Input) > 0 && request.Input[len(request.Input)-1].Type == "function_call_output"
	if answered {
		m.outputs = append(m.outputs, string(request.Input[len(request.Input)-1].Output))
	}
	m.mu.Unlock()
	w.Header().Set("Content-Type", "text/event-stream")
	send := func(event map[string]any) {
		data, _ := json.Marshal(event)
		fmt.Fprintf(w, "event: %s\ndata: %s\n\n", event["type"], data)
	}
	send(map[string]any{"type": "response.created", "response": map[string]any{"id": id}})
	if answered {
		send(map[string]any{"type": "response.output_item.done", "item": map[string]any{"type": "message", "role": "assistant", "id": "msg_" + id, "content": []any{map[string]any{"type": "output_text", "text": "ok"}}}})
	} else {
		send(map[string]any{"type": "response.output_item.done", "item": map[string]any{"type": "function_call", "id": "fc_" + id, "call_id": "call_" + id, "namespace": "mcp__agenthail", "name": "agenthail_whoami", "arguments": "{}"}})
	}
	send(map[string]any{"type": "response.completed", "response": map[string]any{"id": id, "usage": map[string]any{"input_tokens": 10, "output_tokens": 1, "total_tokens": 11, "input_tokens_details": map[string]any{"cached_tokens": 0}, "output_tokens_details": map[string]any{"reasoning_tokens": 0}}}})
}

func newCodexMoveNodeWith(t *testing.T, model http.Handler) *codexMoveNode {
	t.Helper()
	allowLoopbackHosts(t)
	real := codextest.StartReal(t, model)
	codex := codexsurface.NewCodexIn(codexsurface.CodexHome{Codex: real.CodexHome, State: filepath.Join(real.Home, ".agenthail")}, "")
	reg, err := registry.Open(registrytest.Path(t))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = reg.Close() })
	d := newTestDaemon(t, reg, []surface.Surface{codex})
	node := &federationNode{daemon: d, reg: reg, gate: &actionGate{}}
	node.handler = d.dashboardHandler(&dashboardServer{token: dashboardTestToken})
	mcp := mcpServer(t, d)
	d.attachMCPCredentials(strings.TrimPrefix(mcp.URL, "http://"))
	cwd := filepath.Join(real.Home, "work", "widget")
	if err := os.MkdirAll(cwd, 0o700); err != nil {
		t.Fatal(err)
	}
	return &codexMoveNode{federationNode: node, real: real, codex: codex, cwd: cwd}
}

// A thread that moves to a host which shows it as the sender's, and back,
// calls its agenthail tools as itself after each move.
func TestACodexThreadKeepsItsAgenthailToolsMovingAwayAndBack(t *testing.T) {
	first, second := &turnWhoamiModel{}, &turnWhoamiModel{}
	a, b := newCodexMoveNodeWith(t, first), newCodexMoveNodeWith(t, second)
	elsewhere := t.TempDir()
	t.Setenv("HOME", elsewhere)
	t.Setenv("CODEX_HOME", filepath.Join(elsewhere, ".codex"))
	checkoutsIn(t, a.cwd, b.real.Home, b.federationNode)
	if _, err := a.reg.AddProject(registry.ProjectRecord{ID: "project-widget", WorkspaceRoot: a.cwd, Title: "widget", Added: true}, ""); err != nil {
		t.Fatal(err)
	}
	a.serve(t, nil)
	b.serve(t, nil)
	roots := testRoots(a.server)
	roots.AddCert(b.server.Certificate())
	a.start(t, roots)
	b.start(t, roots)
	toB, toA := a.pair(t, b.federationNode, "hb"), b.pair(t, a.federationNode, "ha")
	testkit.Eventually(t, "both hosts connected", 10*time.Second, func() bool {
		return a.daemon.hostConnected(toB.ID) && b.daemon.hostConnected(toA.ID)
	})

	ctx := context.Background()
	started, _, err := a.codex.StartSession(ctx, surface.SessionStartOptions{Message: "who am I", Cwd: a.cwd})
	if err != nil {
		t.Fatal(err)
	}
	session := a.idle(t, started.ID, "the first turn to end")
	if err := a.reg.RecordObservedSession(*session); err != nil {
		t.Fatal(err)
	}
	whoami := func(node *codexMoveNode, model *turnWhoamiModel, host string) {
		t.Helper()
		model.mu.Lock()
		before := len(model.outputs)
		model.mu.Unlock()
		current, err := node.reg.Session(session.ID)
		if err != nil {
			t.Fatal(err)
		}
		if sent, err := node.codex.Send(ctx, current, "who am I"); err != nil || !sent.Accepted {
			t.Fatalf("a send on %s: %+v %v", host, sent, err)
		}
		testkit.Eventually(t, "the tool to answer as the thread on "+host, 60*time.Second, func() bool {
			model.mu.Lock()
			defer model.mu.Unlock()
			return len(model.outputs) > before && strings.Contains(model.outputs[len(model.outputs)-1], `sessionId\":\"`+session.ID)
		})
		node.idle(t, session.ID, "the turn on "+host+" to end")
	}
	whoami(a, first, "ha")
	for _, hop := range []struct {
		from, to *codexMoveNode
		host     string
		model    *turnWhoamiModel
	}{{a, b, "hb", second}, {b, a, "ha", first}} {
		testkit.Eventually(t, "the target to show the thread as the sender's", 30*time.Second, func() bool {
			hop.from.daemon.discoverCatalog(ctx)
			owner, _ := hop.to.reg.SessionHost(session.ID)
			return owner == hop.from.daemon.hostIdentity().ID
		})
		result, err := hop.from.daemon.moveSession(ctx, sessionMoveRequest{SessionID: session.ID, Host: hop.host})
		if err != nil || result.Move.State != registry.MoveDone {
			t.Fatalf("move to %s: %+v %v", hop.host, result.Move, err)
		}
		status := dialAppServer(t, hop.to.real.Socket()).call(t, "mcpServerStatus/list", map[string]any{"threadId": session.ID, "serverName": surface.MCPServerName, "detail": "toolsAndAuthOnly"})
		servers, _ := status["data"].([]any)
		connected := false
		for _, server := range servers {
			entry, _ := server.(map[string]any)
			connected = connected || entry["name"] == surface.MCPServerName && entry["runtimeStatus"] == "connected"
		}
		if !connected {
			t.Fatalf("the thread came up on %s without its agenthail MCP server: %v", hop.host, status)
		}
		whoami(hop.to, hop.model, hop.host)
	}
}
