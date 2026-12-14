package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/tidwall/gjson"
	"github.com/zm2231/agenthail/internal/claudehost"
	"github.com/zm2231/agenthail/internal/claudehost/claudehosttest"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/registry/registrytest"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/claudesurface"
	"github.com/zm2231/agenthail/internal/surface/claudesurface/claudetest"
	"github.com/zm2231/agenthail/internal/testkit"
	"time"
)

func addClaudeRoot(t *testing.T, home string) string {
	t.Helper()
	root := filepath.Join(home, ".work", ".claude")
	if err := os.MkdirAll(root, 0700); err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(filepath.Join(home, ".agenthail"), 0700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(home, ".agenthail", "config.json"), []byte(`{"claudeConfigDirs":["`+root+`"]}`), 0600); err != nil {
		t.Fatal(err)
	}
	return root
}

func writeProjectEntry(t *testing.T, path, cwd string) {
	t.Helper()
	entry := `{"projects":{"` + cwd + `":{"hasTrustDialogAccepted":true,"mcpServers":{"docs":{"command":"docs-mcp"}}}}}`
	if err := os.WriteFile(path, []byte(entry), 0600); err != nil {
		t.Fatal(err)
	}
}

func transcriptUnder(root, conversation string) string {
	found, _ := filepath.Glob(filepath.Join(root, "projects", "*", conversation+".jsonl"))
	if len(found) != 1 {
		return ""
	}
	return found[0]
}

func rootMoveNode(t *testing.T) (*moveNode, string, string) {
	t.Helper()
	return rootMoveNodeThrough(t, func(claude *claudesurface.Claude) surface.Surface { return claude })
}

func rootMoveNodeThrough(t *testing.T, adapter func(*claudesurface.Claude) surface.Surface) (*moveNode, string, string) {
	t.Helper()
	return rootMoveNodeAt(t, registrytest.Path(t), adapter)
}

func rootMoveNodeAt(t *testing.T, path string, adapter func(*claudesurface.Claude) surface.Surface) (*moveNode, string, string) {
	t.Helper()
	t.Setenv("HOME", t.TempDir())
	t.Setenv("CLAUDE_CONFIG_DIR", "")
	claudetest.New(t)
	node := moveNodeAt(t, path, claudehosttest.New(t, ""), adapter)
	second := addClaudeRoot(t, node.host.Home)
	cwd, err := filepath.EvalSymlinks(node.host.Cwd)
	if err != nil {
		t.Fatal(err)
	}
	return node, second, cwd
}

func TestAnIdleSessionMovesToAnotherAccountOnItsHostWithItsProjectConfig(t *testing.T) {
	node, second, cwd := rootMoveNode(t)
	session := startMovable(t, node)
	writeProjectEntry(t, filepath.Join(node.host.Home, ".claude.json"), cwd)

	result, err := node.daemon.moveSessionToRoot(context.Background(), sessionMoveRequest{SessionID: session.ID, Root: "work"})
	if err != nil {
		t.Fatal(err)
	}
	if result.Move.State != registry.MoveDone || result.Root != "work" || result.Stopped != "host" {
		t.Fatalf("result=%+v", result)
	}
	if transcriptUnder(filepath.Join(node.host.Home, ".claude"), session.ID) != "" || transcriptUnder(second, session.ID) == "" {
		t.Fatal("the transcript did not move to the other account")
	}
	if owner, _ := node.reg.SessionHost(session.ID); owner != "" {
		t.Fatalf("a same-host move gave the session to %q", owner)
	}
	spawns := node.host.Spawns(t, session.ID)
	if last := spawns[len(spawns)-1]; last.ConfigDir == nil || *last.ConfigDir != second {
		t.Fatalf("the session resumed in %v, want %s", last.ConfigDir, second)
	}
	source, _ := os.ReadFile(filepath.Join(node.host.Home, ".claude.json"))
	target, _ := os.ReadFile(filepath.Join(second, ".claude.json"))
	key := "projects." + strings.ReplaceAll(cwd, ".", `\.`)
	if !gjson.GetBytes(target, key).Exists() || gjson.GetBytes(target, key+".mcpServers").Raw != gjson.GetBytes(source, key+".mcpServers").Raw {
		t.Fatalf("the target account's project entry is %s", target)
	}
	if reason, _ := node.reg.SessionMoveRefusal(session.ID, false); reason != "" {
		t.Fatalf("a finished move still holds the session: %s", reason)
	}
}

func TestASessionMovingItselfIsAnsweredDuringItsTurnAndMovesWhenTheTurnEnds(t *testing.T) {
	node, second, _ := rootMoveNode(t)
	session := startMovable(t, node)
	release := filepath.Join(t.TempDir(), "release")
	client := claudehost.NewClient(node.host.Home)
	if _, err := client.Send(context.Background(), claudehost.SendRequest{SessionID: session.ID, UUID: uuid.NewString(), Text: "WAIT " + release}); err != nil {
		t.Fatal(err)
	}
	testkit.Eventually(t, "the turn to start", 15*time.Second, func() bool { return hostState(t, client, session.ID) == "busy" })
	if response := node.request(t, http.MethodPost, "/api/v1/session-moves", map[string]any{"sessionId": session.ID, "root": "nobody"}); response.Code != http.StatusConflict || !strings.Contains(response.Body.String(), "move_refused") {
		t.Fatalf("a move to an unknown account answered %d %s", response.Code, response.Body)
	}

	answered := make(chan *httptest.ResponseRecorder, 1)
	go func() {
		answered <- node.request(t, http.MethodPost, "/api/v1/session-moves", map[string]any{"sessionId": session.ID, "root": "work", "waitSeconds": 600})
	}()
	select {
	case response := <-answered:
		if response.Code != http.StatusAccepted || !strings.Contains(response.Body.String(), `"pending":true`) {
			t.Fatalf("status=%d body=%s", response.Code, response.Body)
		}
	case <-time.After(10 * time.Second):
		if err := os.WriteFile(release, nil, 0600); err != nil {
			t.Fatalf("the move answered only after the turn that asked for it, and the turn cannot be released: %v", err)
		}
		t.Fatal("the move answered only after the turn that asked for it")
	}
	if response := node.request(t, http.MethodPost, "/api/v1/session-moves", map[string]any{"sessionId": session.ID, "root": "work"}); response.Code != http.StatusConflict || !strings.Contains(response.Body.String(), "already waiting for it to be idle") {
		t.Fatalf("a second move while the first waits answered %d %s", response.Code, response.Body)
	}
	if transcriptUnder(second, session.ID) != "" {
		t.Fatal("the session moved while its turn ran")
	}

	if err := os.WriteFile(release, nil, 0600); err != nil {
		t.Fatal(err)
	}
	testkit.Eventually(t, "the session to move once its turn ended", 20*time.Second, func() bool {
		return transcriptUnder(second, session.ID) != ""
	})
	testkit.Eventually(t, "the move to finish", 10*time.Second, func() bool {
		moves, err := node.reg.SessionMoves(false)
		return err == nil && len(moves) == 1 && moves[0].State == registry.MoveDone
	})
}

func TestACoordinatorMovesToAnotherAccountKeepingItsRoleChannelsAndRelays(t *testing.T) {
	node, second, cwd := rootMoveNode(t)
	session := startMovable(t, node)
	listener := startMovable(t, node)
	if err := node.reg.SetAlias("widget-lead", session.ID); err != nil {
		t.Fatal(err)
	}
	if _, err := node.reg.SetCoordinator(registry.CoordinatorSpec{ProjectID: "widget", Name: "widget-lead", Surface: "claude", ProjectRoot: cwd, Cwd: cwd}, registry.CoordinatorChange{SessionID: session.ID, ChangedBy: "fixture"}); err != nil {
		t.Fatal(err)
	}
	if _, err := node.reg.CreateChannel("builders"); err != nil {
		t.Fatal(err)
	}
	if err := node.reg.AddToChannel("builders", session.ID); err != nil {
		t.Fatal(err)
	}
	relay := relayFrom(t, node, session, listener.ID)
	captured := takeTurn(t, node, session.ID, "captured before the move")
	cursor, err := node.reg.RelaySourceCursor(session.ID)
	if err != nil {
		t.Fatal(err)
	}
	batch, err := node.claude.ReadCompletions(context.Background(), session, cursor)
	if err != nil {
		t.Fatal(err)
	}
	if err := node.reg.CaptureRelayCompletions(session.ID, cursor, batch); err != nil || len(batch.Events) != 1 {
		t.Fatalf("captured %d completions before the move, err=%v", len(batch.Events), err)
	}
	unread := takeTurn(t, node, session.ID, "unread before the move")

	if _, err := node.daemon.moveSessionToRoot(context.Background(), sessionMoveRequest{SessionID: session.ID, Root: "work"}); err != nil {
		t.Fatal(err)
	}
	if transcriptUnder(second, session.ID) == "" {
		t.Fatal("the coordinator did not move to the other account")
	}
	if lead, ok, err := node.reg.CoordinatorOfSession(session.ID); err != nil || !ok || lead.ProjectID != "widget" {
		t.Fatalf("the moved session coordinates %+v ok=%v err=%v, want widget", lead, ok, err)
	}
	if alias, _ := node.reg.ReverseAlias(session.ID); alias != "widget-lead" {
		t.Fatalf("the moved coordinator is @%q, want @widget-lead", alias)
	}
	if members, err := node.reg.ChannelMembers("builders"); err != nil || len(members) != 1 || members[0] != session.ID {
		t.Fatalf("builders has %v err=%v, want the moved session", members, err)
	}
	if routes := routesFrom(t, node, session.ID); len(routes) != 1 || routes[0].ID != relay || !routes[0].Active {
		t.Fatalf("relays after the move: %+v, want relay #%d still active", routes, relay)
	}

	moved, err := node.reg.Session(session.ID)
	if err != nil {
		t.Fatal(err)
	}
	after := takeTurn(t, node, session.ID, "after the move")
	testkit.Eventually(t, "the relay to forward every completion", 15*time.Second, func() bool {
		node.daemon.syncRelays(context.Background(), node.claude, moved)
		return relayForwards(t, node, listener.ID, after) == 1
	})
	for _, text := range []string{captured, unread, after} {
		if forwarded := relayForwards(t, node, listener.ID, text); forwarded != 1 {
			t.Errorf("the relay forwarded %q %d times, want once", text, forwarded)
		}
	}
}

func TestAMoveToAnUnknownOrTheSameAccountLeavesTheSessionWhereItWas(t *testing.T) {
	node, second, _ := rootMoveNode(t)
	session := startMovable(t, node)
	for _, root := range []string{"nobody", "default"} {
		_, err := node.daemon.moveSessionToRoot(context.Background(), sessionMoveRequest{SessionID: session.ID, Root: root})
		var refused MoveRefusedError
		if !errors.As(err, &refused) {
			t.Fatalf("a move to %s: %v", root, err)
		}
		if hostedPID(t, node, session.ID) == 0 {
			t.Fatalf("a refused move to %s left the session stopped", root)
		}
		spawns := node.host.Spawns(t, session.ID)
		if last := spawns[len(spawns)-1]; last.ConfigDir != nil && *last.ConfigDir == second {
			t.Fatalf("a refused move to %s started the session under the other account", root)
		}
	}
	node.daemon.discoverCatalog(context.Background())
	testkit.Eventually(t, "the session to be listed running where it was", 15*time.Second, func() bool { return listedOn(t, node, "", session.ID) })
	if transcriptUnder(filepath.Join(node.host.Home, ".claude"), session.ID) == "" || transcriptUnder(second, session.ID) != "" {
		t.Fatal("a refused move took the transcript away")
	}
	if reason, _ := node.reg.SessionMoveRefusal(session.ID, false); reason != "" {
		t.Fatalf("a refused move still holds the session: %s", reason)
	}
}

func TestAMoveToAPairedHostLandsInTheAccountItNames(t *testing.T) {
	source, target, _, _ := movePair(t)
	second := addClaudeRoot(t, target.host.Home)
	session := startMovable(t, source)
	if _, err := source.daemon.moveSession(context.Background(), sessionMoveRequest{SessionID: session.ID, Host: "server", Root: "nobody"}); err == nil || !strings.Contains(err.Error(), "nobody") {
		t.Fatalf("a move into an account the target lacks: %v", err)
	}
	if path := claudeTranscriptIn(t, source.host.Home, session.ID); path == "" {
		t.Fatal("a refused move took the transcript away")
	}
	result, err := source.daemon.moveSession(context.Background(), sessionMoveRequest{SessionID: session.ID, Host: "server", Root: "work"})
	if err != nil {
		t.Fatal(err)
	}
	if result.Move.State != registry.MoveDone {
		t.Fatalf("result=%+v", result)
	}
	if transcriptUnder(second, session.ID) == "" || transcriptUnder(filepath.Join(target.host.Home, ".claude"), session.ID) != "" {
		t.Fatal("the session did not land in the named account on the target")
	}
	spawns := target.host.Spawns(t, session.ID)
	if len(spawns) != 1 || spawns[0].ConfigDir == nil || *spawns[0].ConfigDir != second {
		t.Fatalf("target spawns=%+v, want one resume in %s", spawns, second)
	}
}

func TestAMoveToAPairedHostLandsInAProxyRootItNames(t *testing.T) {
	source, target, _, _ := movePair(t)
	pool := filepath.Join(target.host.Home, ".pool", ".claude")
	writeUsageFixture(t, map[string]string{
		filepath.Join(target.host.Home, ".agenthail", "config.json"): `{"claudeConfigDirs":[{"path":"` + pool + `","proxy":"shared"}],"proxies":[{"name":"shared","url":"http://127.0.0.1:9"}]}`,
		filepath.Join(pool, ".claude.json"):                          `{}`,
	})
	session := startMovable(t, source)
	if _, err := source.daemon.moveSession(context.Background(), sessionMoveRequest{SessionID: session.ID, Host: "server", Root: "pool"}); err != nil {
		t.Fatal(err)
	}
	if transcriptUnder(pool, session.ID) == "" {
		t.Fatal("the session did not land in the proxy root on the target")
	}
	spawns := target.host.Spawns(t, session.ID)
	if len(spawns) != 1 || spawns[0].ConfigDir == nil || *spawns[0].ConfigDir != pool {
		t.Fatalf("target spawns=%+v, want one resume in %s", spawns, pool)
	}
}

func TestAMoveToAHostThatIgnoresTheAccountIsRefused(t *testing.T) {
	source, target, _, _ := movePair(t)
	addClaudeRoot(t, target.host.Home)
	session := startMovable(t, source)
	target.gate.rootlessPrepare.Store(true)
	_, err := source.daemon.moveSession(context.Background(), sessionMoveRequest{SessionID: session.ID, Host: "server", Root: "work"})
	if err == nil || !strings.Contains(err.Error(), "cannot place a moved session in a chosen account") {
		t.Fatalf("a move to a host that ignores its account: %v", err)
	}
	if path := claudeTranscriptIn(t, source.host.Home, session.ID); path == "" {
		t.Fatal("a refused move took the transcript away")
	}
	if spawns := target.host.Spawns(t, session.ID); len(spawns) != 0 {
		t.Fatalf("the target started the session: %+v", spawns)
	}
}

func TestADaemonThatStoppedDuringARootMoveSettlesItWhenItStarts(t *testing.T) {
	node, second, _ := rootMoveNode(t)
	session := startMovable(t, node)
	self := node.daemon.hostIdentity().ID
	moveID := "6a1b0c9d-1111-4222-8333-944455550001"
	manifest, _ := json.Marshal(moveManifest{ID: moveID, Conversation: session.ID, SourceHost: self, Surface: surface.KindClaude, Root: "work"})
	if err := node.reg.BeginMoveOut(moveID, session.ID, self, manifest, registry.MoveCarry{}, ""); err != nil {
		t.Fatal(err)
	}
	if err := node.claude.ArchiveMove(session.ID, moveID); err != nil {
		t.Fatal(err)
	}
	node.daemon.failInterruptedMoves()
	if move, _ := node.reg.SessionMove(moveID); move.State != registry.MoveFailed {
		t.Fatalf("move=%+v", move)
	}
	if transcriptUnder(filepath.Join(node.host.Home, ".claude"), session.ID) == "" || transcriptUnder(second, session.ID) != "" {
		t.Fatal("an unplaced move did not come back to its account")
	}
}
