package daemon

import (
	"bufio"
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

type mcpConnect struct {
	SessionID string `json:"sessionId"`
	PID       int    `json:"pid"`
	Failure   string `json:"failure"`
}

func mcpConnects(t *testing.T, node *moveNode, sessionID string) []mcpConnect {
	t.Helper()
	file, err := os.Open(filepath.Join(node.host.ClaudeDir, "mcp-connects.jsonl"))
	if os.IsNotExist(err) {
		return nil
	}
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	var connects []mcpConnect
	scanner := bufio.NewScanner(file)
	for scanner.Scan() {
		var connect mcpConnect
		if err := json.Unmarshal(scanner.Bytes(), &connect); err != nil {
			t.Fatal(err)
		}
		if connect.SessionID == sessionID {
			connects = append(connects, connect)
		}
	}
	return connects
}

func serveMCP(t *testing.T, node *moveNode) {
	t.Helper()
	server := mcpServer(t, node.daemon)
	node.daemon.attachMCPCredentials(strings.TrimPrefix(server.URL, "http://"))
}

// A target that already shows the session as the source's, from the
// source's catalog, still gives the resumed Claude a credential its MCP
// server accepts: the session is the target's from the moment its files
// arrive, not only once the move is recorded.
func TestAMovedSessionTheTargetMirroredConnectsItsMCPServerThere(t *testing.T) {
	t.Setenv("FAKE_CLAUDE_MCP_CONNECT", "1")
	source, target, _, _ := movePair(t)
	serveMCP(t, target)
	session := startMovable(t, source)

	sourceID := source.daemon.hostIdentity().ID
	if _, err := target.reg.AddHost(registry.PairedHost{ID: sourceID, Name: "client", Endpoint: "https://client.example", Address: "100.64.0.3", Token: "ahd_synthetic"}); err != nil {
		t.Fatal(err)
	}
	mirror := *session
	mirror.Status = surface.StatusIdle
	if _, _, err := target.reg.ApplyHostCatalogRow(sourceID, registry.HostCatalogRow{Session: mirror, EntityID: sourceID + "::" + session.ID, Projection: []byte(`{"id":"` + sourceID + "::" + session.ID + `"}`), Project: json.RawMessage(`null`), Checkout: json.RawMessage(`{}`), ObservedAt: time.Now()}); err != nil {
		t.Fatal(err)
	}
	if owner, _ := target.reg.SessionHost(session.ID); owner != sourceID {
		t.Fatalf("the target's mirror is owned by %q, want the source %s", owner, sourceID)
	}

	result, err := source.daemon.moveSession(context.Background(), sessionMoveRequest{SessionID: session.ID, Host: "server"})
	if err != nil {
		t.Fatal(err)
	}
	if result.Move.State != registry.MoveDone {
		t.Fatalf("move=%+v", result.Move)
	}
	connects := mcpConnects(t, target, session.ID)
	if len(connects) == 0 {
		t.Fatal("the resumed Claude never connected its agenthail MCP server")
	}
	for _, connect := range connects {
		if connect.Failure != "" {
			t.Fatalf("the resumed Claude's agenthail MCP server was refused: %+v", connects)
		}
	}
	moved, err := target.reg.Session(session.ID)
	if err != nil {
		t.Fatal(err)
	}
	if owner, _ := target.reg.SessionHost(session.ID); owner != "" || moved.PID <= 0 {
		t.Fatalf("target row=%+v owner=%q", moved, owner)
	}
}
