package daemon

import (
	"context"
	"fmt"
	"net/http"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/modelcontextprotocol/go-sdk/mcp"
	"github.com/zm2231/agenthail/internal/poll"
	"github.com/zm2231/agenthail/internal/proctable"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/worktree"
)

// recordingServer writes the PORT and session it was given, then runs until
// stopped, as a dev server would.
const recordingServer = `echo "$PORT $AGENTHAIL_SESSION_ID" > "$1"; exec sleep 300`

func runStart(t *testing.T, session *mcp.ClientSession, args map[string]any) map[string]any {
	t.Helper()
	args["action"] = "start"
	out, refused := callMCP(t, session, "agenthail_run", args)
	if refused {
		t.Fatalf("start %v refused: %v", args, out)
	}
	launch, _ := out["launch"].(map[string]any)
	if launch == nil {
		t.Fatalf("start answered %v", out)
	}
	return launch
}

func launchPID(t *testing.T, launch map[string]any) int {
	t.Helper()
	pid, _ := launch["pid"].(float64)
	if pid == 0 {
		t.Fatalf("launch %v has no pid", launch)
	}
	t.Cleanup(func() { _ = syscall.Kill(-int(pid), syscall.SIGKILL) })
	return int(pid)
}

func waitForLine(t *testing.T, path string) []string {
	t.Helper()
	var fields []string
	ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
	defer cancel()
	if err := poll.Until(ctx, 20*time.Millisecond, func() (bool, error) {
		data, _ := os.ReadFile(path)
		fields = strings.Fields(string(data))
		return len(fields) == 2, nil
	}); err != nil {
		t.Fatalf("nothing written to %s", path)
	}
	return fields
}

func running(pid int) bool {
	process, ok := proctable.Lookup(pid)
	return ok && !process.Zombie
}

func launchState(t *testing.T, r *registry.Registry, id string) registry.Launch {
	t.Helper()
	launch, found, err := r.Launch(id)
	if err != nil || !found {
		t.Fatalf("launch %s: found=%t err=%v", id, found, err)
	}
	return launch
}

func withCeiling(t *testing.T, reg *registry.Registry, id string, ceiling sessionCeiling) *surface.Session {
	t.Helper()
	if _, err := reg.WriteDB().Exec(`INSERT OR REPLACE INTO session_ceilings(session_id,ceiling) VALUES(?,?)`, id, string(ceiling.encode())); err != nil {
		t.Fatal(err)
	}
	session, err := reg.Session(id)
	if err != nil {
		t.Fatal(err)
	}
	return session
}

func TestEachSessionsServerGetsItsOwnPortAndArchivingStopsOnlyItsOwn(t *testing.T) {
	f := newMCPAnswerFixture(t)
	dir := t.TempDir()
	workerFile, leadFile := filepath.Join(dir, "worker"), filepath.Join(dir, "lead")
	worker := runStart(t, f.worker, map[string]any{"name": "web", "command": []string{"sh", "-c", recordingServer, "sh", workerFile}})
	lead := runStart(t, f.lead, map[string]any{"name": "web", "command": []string{"sh", "-c", recordingServer, "sh", leadFile}})
	workerPID, leadPID := launchPID(t, worker), launchPID(t, lead)

	workerSeen, leadSeen := waitForLine(t, workerFile), waitForLine(t, leadFile)
	if workerSeen[0] == leadSeen[0] {
		t.Fatalf("two sessions' servers share port %s", workerSeen[0])
	}
	if workerSeen[1] != "worker" || leadSeen[1] != "lead" {
		t.Fatalf("AGENTHAIL_SESSION_ID: worker saw %s, lead saw %s", workerSeen[1], leadSeen[1])
	}
	ports, _ := worker["ports"].([]any)
	if len(ports) != 1 || strconv.Itoa(int(ports[0].(map[string]any)["port"].(float64))) != workerSeen[0] {
		t.Fatalf("the launch says ports %v, the server got %s", ports, workerSeen[0])
	}
	if out, refused := callMCP(t, f.worker, "agenthail_run", map[string]any{"action": "start", "name": "web", "command": []string{"sleep", "1"}}); !refused {
		t.Fatalf("a second web for the same session was started: %v", out)
	}

	if code, answer := workAction(t, f.d, map[string]any{"action": "session-archive", "sessionId": "worker"}); code != http.StatusOK {
		t.Fatal(code, answer)
	}
	f.d.stopRequestedLaunches(t.Context())
	if running(workerPID) {
		t.Fatal("the archived session's server still runs")
	}
	if got := launchState(t, f.r, worker["id"].(string)); got.State != registry.LaunchStopped || got.StopReason != registry.LaunchStopSettled {
		t.Fatalf("archived session's launch %+v", got)
	}
	if !running(leadPID) {
		t.Fatal("another session's server was stopped")
	}
	listed, _ := callMCP(t, f.lead, "agenthail_run", map[string]any{"action": "list"})
	if launches, _ := listed["launches"].([]any); len(launches) != 1 || launches[0].(map[string]any)["state"] != registry.LaunchRunning {
		t.Fatalf("lead lists %v", listed)
	}
	if out, refused := callMCP(t, f.lead, "agenthail_run", map[string]any{"action": "stop", "name": "web"}); refused || out["launch"].(map[string]any)["state"] != registry.LaunchStopped {
		t.Fatalf("stop answered %v", out)
	}
	if running(leadPID) {
		t.Fatal("a stopped server still runs")
	}
}

func TestALaunchForOneTurnStopsWhenTheTurnCompletesAndASettledOneKeepsRunning(t *testing.T) {
	f := newMCPAnswerFixture(t)
	turn := runStart(t, f.worker, map[string]any{"name": "build", "until": "turn", "command": []string{"sleep", "300"}})
	kept := runStart(t, f.worker, map[string]any{"name": "web", "command": []string{"sleep", "300"}})
	turnPID, keptPID := launchPID(t, turn), launchPID(t, kept)
	f.d.requestLaunchStop("worker", []string{registry.LaunchUntilTurn}, registry.LaunchStopTurn, turnLaunchCutoff(time.Now()))
	f.d.stopRequestedLaunches(t.Context())
	if running(turnPID) {
		t.Fatal("a launch for the turn outlived it")
	}
	if !running(keptPID) {
		t.Fatal("a launch until settled was stopped with the turn")
	}
}

func TestARestartedDaemonKeepsALiveLaunchAndEndsOneThatExited(t *testing.T) {
	f := newMCPAnswerFixture(t)
	live := runStart(t, f.worker, map[string]any{"name": "web", "command": []string{"sleep", "300"}})
	gone := runStart(t, f.worker, map[string]any{"name": "job", "command": []string{"sleep", "300"}})
	launchPID(t, live)
	gonePID := launchPID(t, gone)
	if err := syscall.Kill(gonePID, syscall.SIGKILL); err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
	defer cancel()
	_ = poll.Until(ctx, 20*time.Millisecond, func() (bool, error) { return !running(gonePID), nil })

	restarted := newTestDaemon(t, f.r, nil)
	restarted.checkLaunches()
	if got := launchState(t, f.r, live["id"].(string)); got.State != registry.LaunchRunning {
		t.Fatalf("a launch still running after a restart reads %+v", got)
	}
	if got := launchState(t, f.r, gone["id"].(string)); got.State != registry.LaunchExited {
		t.Fatalf("a launch that exited reads %+v", got)
	}
}

func TestAWorktreesLaunchesAreStoppedBeforeItIsRemoved(t *testing.T) {
	checkout := pushedCheckout(t)
	d, reg, _, _, _ := daemonFixture(t)
	full := sessionCeiling{Permission: "full", Roots: []string{checkout}}
	code, answer := workAction(t, d, map[string]any{"action": "session-create", "surface": "codex", "message": "Build", "cwd": filepath.Join(checkout, "app"), "isolation": "worktree", "alias": "builder", "ceiling": full.encode()})
	if code != http.StatusCreated {
		t.Fatal(code, answer)
	}
	path := filepath.Join(checkout, worktree.Dir, "ah-builder")
	session := withCeiling(t, reg, "started", sessionCeiling{Permission: "full", Roots: []string{path}})
	server := mcpServer(t, d)
	client := mcpSession(t, server, issueMCPToken(t, d, *session))
	launched := runStart(t, client, map[string]any{"name": "web", "command": []string{"sleep", "300"}})
	pid := launchPID(t, launched)
	if launched["cwd"] != filepath.Join(path, "app") {
		t.Fatalf("launched in %v, not the session's folder in its worktree", launched["cwd"])
	}
	if out, refused := callMCP(t, client, "agenthail_run", map[string]any{"action": "start", "command": []string{"sleep", "1"}, "cwd": checkout}); !refused {
		t.Fatalf("a launch outside the session's ceiling was started: %v", out)
	}

	helper := surface.Session{ID: "helper", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexAppServer, Status: surface.StatusIdle, Cwd: filepath.Join(path, "app")}
	if err := reg.RecordObservedSession(helper); err != nil {
		t.Fatal(err)
	}
	helperClient := mcpSession(t, server, issueMCPToken(t, d, *withCeiling(t, reg, "helper", sessionCeiling{Permission: "full", Roots: []string{path}})))
	helperPID := launchPID(t, runStart(t, helperClient, map[string]any{"name": "api", "command": []string{"sleep", "300"}}))

	if code, answer := workAction(t, d, map[string]any{"action": "session-archive", "sessionId": "started"}); code != http.StatusOK {
		t.Fatal(code, answer)
	}
	settleIdle(t, reg, "started")
	if out, refused := callMCP(t, helperClient, "agenthail_run", map[string]any{"action": "start", "name": "late", "command": []string{"sleep", "300"}}); !refused || !strings.Contains(fmt.Sprint(out), "settled") {
		t.Fatalf("a launch inside a settled worktree was started: %v", out)
	}
	d.stopRequestedLaunches(t.Context())
	if running(pid) {
		t.Fatal("archiving the session left its server running")
	}
	if code, answer := workAction(t, d, map[string]any{"action": "work-clean", "sessionId": "started"}); code != http.StatusOK {
		t.Fatal(code, answer)
	}
	if running(helperPID) {
		t.Fatal("the worktree was cleaned while another session's server still ran in it")
	}
	if _, err := os.Stat(path); !os.IsNotExist(err) {
		t.Fatalf("worktree kept after its launches stopped: %v %+v", err, workOf(t, reg, "started"))
	}
}

func TestASessionHeldToItsSandboxCannotLaunch(t *testing.T) {
	checkout := pushedCheckout(t)
	d, reg, _, _, _ := daemonFixture(t)
	edits := sessionCeiling{Permission: "edits", Roots: []string{checkout}}
	if code, answer := workAction(t, d, map[string]any{"action": "session-create", "surface": "codex", "message": "Build", "cwd": checkout, "alias": "sandboxed", "ceiling": edits.encode()}); code != http.StatusCreated {
		t.Fatal(code, answer)
	}
	session := withCeiling(t, reg, "started", edits)
	client := mcpSession(t, mcpServer(t, d), issueMCPToken(t, d, *session))
	out, refused := callMCP(t, client, "agenthail_run", map[string]any{"action": "start", "command": []string{"sleep", "1"}})
	if !refused || !strings.Contains(fmt.Sprint(out), "exceeds_ceiling") {
		t.Fatalf("a sandboxed session launched: %v", out)
	}
}
