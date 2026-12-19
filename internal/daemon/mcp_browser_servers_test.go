package daemon

import (
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"testing"

	"github.com/modelcontextprotocol/go-sdk/mcp"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/testnode"
)

const listenerScript = `import net from 'node:net';
import fs from 'node:fs';
import { spawn } from 'node:child_process';
const [mode, dir] = process.argv.slice(2);
if (mode === 'detach') {
  spawn(process.execPath, [process.argv[1], 'orphan', dir], { detached: true, stdio: 'ignore' }).unref();
} else {
  const server = net.createServer(socket => { fs.appendFileSync(dir + '/accepted', 'x'); socket.destroy(); });
  server.listen(0, '127.0.0.1', () => fs.writeFileSync(dir + '/ready', server.address().port + ' ' + process.pid));
  setTimeout(() => process.exit(), 120_000).unref();
  if (mode === 'serve') process.stdin.on('end', () => process.exit()).resume();
}
`

type testListener struct {
	dir  string
	port int
	pid  int
}

func startListener(t *testing.T, script, mode string, env ...string) testListener {
	t.Helper()
	dir, err := os.MkdirTemp(filepath.Dir(script), "listener")
	if err != nil {
		t.Fatal(err)
	}
	cmd := exec.Command(testnode.Path(t), script, mode, dir)
	cmd.Env = append(surface.AgentEnv(os.Environ()), env...)
	if mode == "serve" {
		stdin, err := cmd.StdinPipe()
		if err != nil {
			t.Fatal(err)
		}
		t.Cleanup(func() { stdin.Close() })
	}
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		cmd.Process.Kill()
		cmd.Wait()
	})
	if mode == "detach" {
		if err := cmd.Wait(); err != nil {
			t.Fatal(err)
		}
	}
	var ready []byte
	eventually(t, "the listener is ready", func() bool {
		ready, err = os.ReadFile(filepath.Join(dir, "ready"))
		return err == nil && len(ready) > 0
	})
	fields := strings.Fields(string(ready))
	port, _ := strconv.Atoi(fields[0])
	pid, _ := strconv.Atoi(fields[1])
	if mode == "detach" {
		t.Cleanup(func() { killIfRunning(pid, dir) })
	}
	return testListener{dir: dir, port: port, pid: pid}
}

func killIfRunning(pid int, dir string) {
	cmdline, err := exec.Command("ps", "-o", "args=", "-p", strconv.Itoa(pid)).Output()
	if err == nil && strings.Contains(string(cmdline), dir) {
		if process, err := os.FindProcess(pid); err == nil {
			process.Kill()
		}
	}
}

func servedOn(t *testing.T, client *mcp.ClientSession, listener testListener) map[string]any {
	t.Helper()
	args := map[string]any{"action": "servers", "limit": 50}
	for range 1000 {
		out := browse(t, client, args)
		for _, entry := range out["servers"].([]any) {
			if server := entry.(map[string]any); int(server["port"].(float64)) == listener.port && int(server["pid"].(float64)) == listener.pid {
				return server
			}
		}
		next, _ := out["nextCursor"].(string)
		if next == "" {
			break
		}
		args["cursor"] = next
	}
	t.Fatalf("no server on port %d from pid %d", listener.port, listener.pid)
	return nil
}

func TestServersNamesTheSessionThatStartedEachListenerWithoutConnecting(t *testing.T) {
	d, r, _, codex, _ := daemonFixture(t)
	claude := surface.Session{ID: "claude-other", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Status: surface.StatusIdle}
	if err := r.RecordObservedSession(claude); err != nil {
		t.Fatal(err)
	}
	server := mcpServer(t, d)
	codexClient := mcpSession(t, server, issueMCPToken(t, d, codex))
	claudeClient := mcpSession(t, server, issueMCPToken(t, d, claude))

	script := filepath.Join(t.TempDir(), "listener.mjs")
	if err := os.WriteFile(script, []byte(listenerScript), 0o600); err != nil {
		t.Fatal(err)
	}
	tagged := startListener(t, script, "serve", "CODEX_THREAD_ID="+codex.ID)
	orphan := startListener(t, script, "detach", "CODEX_THREAD_ID="+codex.ID)
	untagged := startListener(t, script, "serve")
	claudes := startListener(t, script, "serve", "CLAUDE_CODE_SESSION_ID="+claude.ID)

	first := browse(t, codexClient, map[string]any{"action": "servers", "limit": 2})
	page, _ := first["servers"].([]any)
	if len(page) != 2 || first["nextCursor"] == nil {
		t.Fatalf("a page of 2 = %v, want the session's two listeners and a cursor to the rest", first)
	}
	for _, entry := range page {
		if server := entry.(map[string]any); server["mine"] != true {
			t.Fatalf("the session's own listeners do not lead the list: %v", page)
		}
	}
	for _, mine := range []testListener{tagged, orphan} {
		got := servedOn(t, codexClient, mine)
		if got["session"] != codex.ID || got["mine"] != true || got["command"] != filepath.Base(testnode.Path(t)) || got["address"] != "127.0.0.1" {
			t.Fatalf("listener started by the session = %v", got)
		}
	}
	if got := servedOn(t, codexClient, untagged); got["session"] != nil || got["mine"] != nil {
		t.Fatalf("untagged listener = %v", got)
	}
	if got := servedOn(t, codexClient, claudes); got["session"] != nil || got["mine"] != nil {
		t.Fatalf("a session the caller cannot read is named: %v", got)
	}
	if got := servedOn(t, claudeClient, claudes); got["session"] != claude.ID || got["mine"] != true {
		t.Fatalf("Claude session's own listener = %v", got)
	}
	for _, cursor := range []string{"not a cursor", "9:80:1:127.0.0.1", "0:70000:1:127.0.0.1", "0:0:1:127.0.0.1", "0:80:0:127.0.0.1", "0:80:1:"} {
		if out, refused := callMCP(t, codexClient, "agenthail_browser", map[string]any{"action": "servers", "cursor": cursor}); !refused {
			t.Fatalf("cursor %q was taken: %v", cursor, out)
		}
	}

	for _, listener := range []testListener{tagged, orphan, untagged, claudes} {
		if _, err := os.Stat(filepath.Join(listener.dir, "accepted")); !os.IsNotExist(err) {
			t.Fatalf("listing servers connected to port %d: %v", listener.port, err)
		}
	}
}

func TestServersStayWithinTheReplyLimitWhenAListenerHasAHugeCommandName(t *testing.T) {
	d, _, _, codex, _ := daemonFixture(t)
	client := mcpSession(t, mcpServer(t, d), issueMCPToken(t, d, codex))
	script := filepath.Join(t.TempDir(), "listener.mjs")
	if err := os.WriteFile(script, []byte(listenerScript), 0o600); err != nil {
		t.Fatal(err)
	}
	dir, err := os.MkdirTemp(filepath.Dir(script), "listener")
	if err != nil {
		t.Fatal(err)
	}
	cmd := exec.Command(testnode.Path(t), script, "serve", dir)
	cmd.Args[0] = strings.Repeat("a-very-long-server-name-", 200)
	cmd.Env = append(surface.AgentEnv(os.Environ()), "CODEX_THREAD_ID="+codex.ID)
	stdin, err := cmd.StdinPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		stdin.Close()
		cmd.Process.Kill()
		cmd.Wait()
	})
	eventually(t, "the listener is ready", func() bool {
		ready, err := os.ReadFile(filepath.Join(dir, "ready"))
		return err == nil && len(ready) > 0
	})
	out := browse(t, client, map[string]any{"action": "servers", "limit": 50})
	first := out["servers"].([]any)[0].(map[string]any)
	if command, _ := first["command"].(string); first["mine"] != true || len([]rune(command)) > 80 {
		t.Fatalf("the session's listener with a long name = %v", first)
	}
}
