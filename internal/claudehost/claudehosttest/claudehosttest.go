// Package claudehosttest runs the real Claude host against the fake Claude
// CLI in claude-host/test, under a temporary home.
package claudehosttest

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/claudehost"
	"github.com/zm2231/agenthail/internal/testkit"
	"github.com/zm2231/agenthail/internal/testnode"
)

type Fixture struct {
	Home      string
	Cwd       string
	ClaudeDir string
	// Claude is the CLI the hosts run. It is the fake CLI unless a test sets
	// it before starting a host.
	Claude string
}

type Turn struct {
	UUID     string          `json:"uuid"`
	Text     string          `json:"text"`
	Reply    string          `json:"reply"`
	Origin   json.RawMessage `json:"origin"`
	Priority string          `json:"priority"`
	PID      int             `json:"pid"`
}

// New makes a home short enough for unix socket paths. When home is non-empty
// it is used instead.
func New(t testing.TB, home string) *Fixture {
	t.Helper()
	if home == "" {
		dir, err := os.MkdirTemp("", "ch")
		if err != nil {
			t.Fatal(err)
		}
		home = dir
		t.Cleanup(func() { os.RemoveAll(dir) })
	}
	f := &Fixture{Home: home, Cwd: filepath.Join(home, "work"), ClaudeDir: filepath.Join(home, "fake-claude"), Claude: filepath.Join(hostDir(), "test", "fake-claude.mjs")}
	for _, dir := range []string{f.Cwd, f.ClaudeDir, f.reportDir()} {
		if err := os.MkdirAll(dir, 0700); err != nil {
			t.Fatal(err)
		}
	}
	t.Cleanup(func() {
		left, err := f.Kill()
		if err != nil {
			t.Errorf("find the hosts for %s: %v", f.Home, err)
		}
		if len(left) > 0 {
			t.Errorf("processes for %s outlived the test: %v", f.Home, left)
		}
	})
	return f
}

// Manager starts hosts that report the given version and run the fake CLI,
// which writes its session record and serves its messaging socket.
func (f *Fixture) Manager(t testing.TB, version string, env ...string) *claudehost.Manager {
	t.Helper()
	launch := f.launch(t, "host.mjs", version, env...)
	return &claudehost.Manager{Home: f.Home, Launch: func() (claudehost.Launch, error) { return launch, nil }}
}

func (f *Fixture) launch(t testing.TB, script, version string, env ...string) claudehost.Launch {
	t.Helper()
	node := testnode.Path(t)
	hostDir := testnode.ClaudeHost(t)
	// launchd starts the daemon's host without the environment of the Claude
	// session these tests may run in, whose host sets variables that change
	// what Claude reports.
	var inherited []string
	for _, variable := range os.Environ() {
		if !strings.HasPrefix(variable, "CLAUDE_CODE_") {
			inherited = append(inherited, variable)
		}
	}
	owner := OwnerEnv()
	env = append(append(inherited, "FAKE_CLAUDE_DIR="+f.ClaudeDir, "FAKE_CLAUDE_RECORD=1", "HOME="+f.Home, owner[0],
		owner[1]+" --report-on-signal --report-signal=SIGUSR2 --report-directory="+f.reportDir()), env...)
	return claudehost.Launch{
		Node:    node,
		Script:  filepath.Join(hostDir, script),
		Claude:  f.Claude,
		Version: version,
		Env:     env,
	}
}

// OwnerEnv is the environment that exits a Node process this test starts
// once the test process is gone. Hosts and fake Claudes run in their own
// session, beyond the reach of cleanup in a test that is killed or times out.
// The second entry is NODE_OPTIONS, which callers may extend.
func OwnerEnv() []string {
	return []string{
		"AGENTHAIL_TEST_OWNER_PIDS=" + strconv.Itoa(os.Getpid()),
		"NODE_OPTIONS=--require=" + filepath.Join(hostDir(), "test", "owner-watchdog.cjs"),
	}
}

func hostDir() string {
	_, file, _, _ := runtime.Caller(0)
	return filepath.Join(filepath.Dir(file), "..", "..", "..", "claude-host")
}

// StartProtocol1Host starts the host Agenthail shipped before hosts could
// retire, the way its daemon did. Its fake Claude keeps running once its input
// closes, as a real one was seen doing.
func (f *Fixture) StartProtocol1Host(t testing.TB, version string) claudehost.Hello {
	t.Helper()
	return f.startShippedHost(t, "protocol1-host.mjs", version, "FAKE_CLAUDE_OUTLIVES_INPUT=1")
}

// StartProtocol2Host starts the host Agenthail shipped before protocol 3, the
// way its daemon did, with env added to its fake Claude's. It retires on drain
// and serves its sessions to the end.
func (f *Fixture) StartProtocol2Host(t testing.TB, version string, env ...string) claudehost.Hello {
	t.Helper()
	return f.startShippedHost(t, "protocol2-host.mjs", version, env...)
}

// startShippedHost starts a host script an earlier Agenthail shipped the way
// its daemon did: in its own session, holding the host lock as fd 3.
func (f *Fixture) startShippedHost(t testing.TB, script, version string, env ...string) claudehost.Hello {
	t.Helper()
	launch := f.launch(t, filepath.Join("test", script), version, env...)
	state := claudehost.StateDir(f.Home)
	if err := os.MkdirAll(state, 0700); err != nil {
		t.Fatal(err)
	}
	lock, err := os.OpenFile(filepath.Join(state, "lock"), os.O_CREATE|os.O_RDONLY, 0600)
	if err != nil {
		t.Fatal(err)
	}
	defer lock.Close()
	if err := syscall.Flock(int(lock.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); err != nil {
		t.Fatal(err)
	}
	logFile, err := os.OpenFile(filepath.Join(state, "host.log"), os.O_CREATE|os.O_WRONLY|os.O_APPEND, 0600)
	if err != nil {
		t.Fatal(err)
	}
	defer logFile.Close()
	cmd := exec.Command(launch.Node, launch.Script, "--socket", claudehost.SocketPath(f.Home), "--state", state, "--claude", launch.Claude, "--version", version)
	cmd.Env = launch.Env
	cmd.Dir = state
	cmd.Stdout = logFile
	cmd.Stderr = logFile
	cmd.ExtraFiles = []*os.File{lock}
	cmd.SysProcAttr = &syscall.SysProcAttr{Setsid: true}
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	go func() { _ = cmd.Wait() }()
	client := claudehost.NewClient(f.Home)
	var hello claudehost.Hello
	testkit.Eventually(t, "the shipped host "+script, 15*time.Second, func() bool {
		ctx, cancel := context.WithTimeout(context.Background(), time.Second)
		defer cancel()
		hello, err = client.Hello(ctx)
		return err == nil
	})
	return hello
}

// Peer sends text to a Claude process over its messaging socket, as another
// agent does, so Claude starts the turn itself and the host sends nothing.
func (f *Fixture) Peer(t testing.TB, pid int, text string) {
	t.Helper()
	conn, err := net.Dial("unix", filepath.Join("/tmp/cc-socks", strconv.Itoa(pid)+".sock"))
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	frame, _ := json.Marshal(map[string]any{"type": "user", "from": "claude:peer", "message": map[string]string{"role": "user", "content": text}})
	if _, err := conn.Write(append(frame, '\n')); err != nil {
		t.Fatal(err)
	}
}

// Start starts a host and returns its client.
func (f *Fixture) Start(t testing.TB) claudehost.Client {
	t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()
	client, err := f.Manager(t, "test").Ensure(ctx)
	if err != nil {
		t.Fatal(err)
	}
	return client
}

// Open opens a new session in the host on client's socket and waits until
// discovery can see it. It speaks to the host directly, as the Agenthail that
// started that host did, so it opens sessions in hosts of any protocol.
func (f *Fixture) Open(t testing.TB, client claudehost.Client, sessionID string) claudehost.Session {
	t.Helper()
	return f.OpenInMode(t, client, sessionID, "")
}

// OpenInMode opens a session as Open does, running in permissionMode.
func (f *Fixture) OpenInMode(t testing.TB, client claudehost.Client, sessionID, permissionMode string) claudehost.Session {
	t.Helper()
	conn, err := net.DialTimeout("unix", client.Socket, 5*time.Second)
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	_ = conn.SetDeadline(time.Now().Add(30 * time.Second))
	request, err := json.Marshal(map[string]any{"id": 1, "method": "open", "params": claudehost.OpenRequest{SessionID: sessionID, Cwd: f.Cwd, PermissionMode: permissionMode}})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := conn.Write(append(request, '\n')); err != nil {
		t.Fatal(err)
	}
	line, err := bufio.NewReader(conn).ReadBytes('\n')
	if err != nil {
		t.Fatal(err)
	}
	var reply struct {
		Result claudehost.Session `json:"result"`
		Error  *claudehost.Error  `json:"error"`
	}
	if err := json.Unmarshal(line, &reply); err != nil {
		t.Fatal(err)
	}
	if reply.Error != nil {
		t.Fatal(reply.Error)
	}
	session := reply.Result
	record := filepath.Join(f.Home, ".claude", "sessions", strconv.Itoa(session.PID)+".json")
	testkit.Eventually(t, "the session record", 15*time.Second, func() bool { _, err := os.Stat(record); return err == nil })
	return session
}

// Turns is what the fake CLI ran for a session, in order.
func (f *Fixture) Turns(t testing.TB, sessionID string) []Turn {
	t.Helper()
	data, err := os.ReadFile(filepath.Join(f.ClaudeDir, sessionID+".jsonl"))
	if errors.Is(err, os.ErrNotExist) {
		return nil
	}
	if err != nil {
		t.Fatal(err)
	}
	var out []Turn
	for _, line := range Lines(data) {
		var turn Turn
		if err := json.Unmarshal(line, &turn); err != nil {
			t.Fatal(err)
		}
		out = append(out, turn)
	}
	return out
}

// Containing counts the turns, in every session the fake ran, whose text
// contains text.
func (f *Fixture) Containing(t testing.TB, text string) int {
	t.Helper()
	paths, err := filepath.Glob(filepath.Join(f.ClaudeDir, "*.jsonl"))
	if err != nil {
		t.Fatal(err)
	}
	count := 0
	for _, path := range paths {
		for _, turn := range f.Turns(t, strings.TrimSuffix(filepath.Base(path), ".jsonl")) {
			if strings.Contains(turn.Text, text) {
				count++
			}
		}
	}
	return count
}

// Lines are the complete records of a JSON lines file the fake may be
// appending to while it is read; a last line without its newline is still
// being written.
func Lines(data []byte) [][]byte {
	data = data[:bytes.LastIndexByte(data, '\n')+1]
	var lines [][]byte
	for _, line := range bytes.Split(data, []byte("\n")) {
		if len(bytes.TrimSpace(line)) > 0 {
			lines = append(lines, line)
		}
	}
	return lines
}

type Spawn struct {
	PID       int      `json:"pid"`
	SessionID string   `json:"sessionId"`
	Argv      []string `json:"argv"`
	Cwd       string   `json:"cwd"`
	ConfigDir *string  `json:"configDir"` // nil when the CLI ran without CLAUDE_CONFIG_DIR
	EnvNames  []string `json:"env"`
	EnvValues []string `json:"envValues"`
}

func (s Spawn) Env() map[string]string {
	env := make(map[string]string, len(s.EnvNames))
	for i, name := range s.EnvNames {
		if i < len(s.EnvValues) {
			env[name] = s.EnvValues[i]
		}
	}
	return env
}

// Spawns are the fake CLIs the host started for a session, in order.
func (f *Fixture) Spawns(t testing.TB, sessionID string) []Spawn {
	t.Helper()
	data, err := os.ReadFile(filepath.Join(f.ClaudeDir, "spawns.jsonl"))
	if errors.Is(err, os.ErrNotExist) {
		return nil
	}
	if err != nil {
		t.Fatal(err)
	}
	var out []Spawn
	for _, line := range Lines(data) {
		var spawn Spawn
		if err := json.Unmarshal(line, &spawn); err != nil {
			t.Fatal(err)
		}
		if spawn.SessionID == sessionID {
			out = append(out, spawn)
		}
	}
	return out
}

type Attach struct {
	PID    int
	Bearer string
}

func (f *Fixture) Attached(t testing.TB, sessionID string) []Attach {
	t.Helper()
	data, err := os.ReadFile(filepath.Join(f.ClaudeDir, "controls.jsonl"))
	if errors.Is(err, os.ErrNotExist) {
		return nil
	}
	if err != nil {
		t.Fatal(err)
	}
	var out []Attach
	for _, line := range Lines(data) {
		var control struct {
			SessionID string `json:"sessionId"`
			PID       int    `json:"pid"`
			Subtype   string `json:"subtype"`
			Servers   map[string]struct {
				Headers map[string]string `json:"headers"`
			} `json:"servers"`
		}
		if err := json.Unmarshal(line, &control); err != nil {
			t.Fatal(err)
		}
		if control.SessionID == sessionID && control.Subtype == "mcp_set_servers" {
			out = append(out, Attach{PID: control.PID, Bearer: strings.TrimPrefix(control.Servers["agenthail"].Headers["Authorization"], "Bearer ")})
		}
	}
	return out
}

// Refuse makes the fake CLI exit with message before it starts the session.
func (f *Fixture) Refuse(t testing.TB, sessionID, message string) {
	t.Helper()
	if err := os.WriteFile(filepath.Join(f.ClaudeDir, "refuse-"+sessionID), []byte(message), 0600); err != nil {
		t.Fatal(err)
	}
}

// KillHost kills only the host, as a crash would. Its CLIs keep running
// until they finish their turn.
func (f *Fixture) KillHost(t testing.TB) {
	t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	client := claudehost.NewClient(f.Home)
	hello, err := client.Hello(ctx)
	if err != nil {
		t.Fatal(err)
	}
	_ = syscall.Kill(hello.PID, syscall.SIGKILL)
	testkit.Eventually(t, "the host to exit", 15*time.Second, func() bool { return !Alive(hello.PID) })
}

// Kill stops every host serving this home and every fake CLI started for it,
// whether or not a host still answers, since hosts and CLIs run in their own
// sessions and nothing else stops them. It waits for them to exit and returns
// any that did not.
func (f *Fixture) Kill() ([]int, error) {
	hosts, err := f.hostPIDs()
	pids := append(hosts, f.cliPIDs()...)
	for _, pid := range pids {
		_ = syscall.Kill(pid, syscall.SIGKILL)
	}
	var left []int
	for deadline := time.Now().Add(5 * time.Second); ; time.Sleep(25 * time.Millisecond) {
		left = left[:0]
		for _, pid := range pids {
			if f.owns(pid) {
				left = append(left, pid)
			}
		}
		if len(left) == 0 || time.Now().After(deadline) {
			break
		}
	}
	for _, pid := range f.cliPIDs() {
		if !f.owns(pid) {
			_ = os.Remove(filepath.Join("/tmp/cc-socks", strconv.Itoa(pid)+".sock"))
		}
	}
	return left, err
}

// HostPIDs are the running host processes serving this home.
func (f *Fixture) HostPIDs(t testing.TB) []int {
	t.Helper()
	pids, err := f.hostPIDs()
	if err != nil {
		t.Fatal(err)
	}
	return pids
}

func (f *Fixture) hostPIDs() ([]int, error) {
	running, err := processes()
	if err != nil {
		return nil, err
	}
	var pids []int
	for pid, command := range running {
		if f.isHost(command) {
			pids = append(pids, pid)
		}
	}
	return pids, nil
}

func (f *Fixture) isHost(command string) bool {
	return strings.Contains(command, "host.mjs") && strings.Contains(command, "--socket "+claudehost.SocketPath(f.Home))
}

// cliPIDs are the fake CLIs started for this home, from the spawn log they
// write when they start.
func (f *Fixture) cliPIDs() []int {
	data, err := os.ReadFile(filepath.Join(f.ClaudeDir, "spawns.jsonl"))
	if err != nil {
		return nil
	}
	var pids []int
	for _, line := range Lines(data) {
		var spawn struct {
			PID int `json:"pid"`
		}
		if json.Unmarshal(line, &spawn) == nil && spawn.PID > 0 {
			pids = append(pids, spawn.PID)
		}
	}
	return pids
}

// owns reports whether pid is still a live host or fake CLI, so a reused pid
// is never mistaken for one.
func (f *Fixture) owns(pid int) bool {
	command := commandLine(pid)
	return f.isHost(command) || strings.Contains(command, "fake-claude.mjs")
}

// Diagnose describes the host serving this home, for a test that timed out
// waiting on it: the last error the test saw, the host process and its open
// files, the socket, the host log, and what the host is doing (Node's
// diagnostic report, plus a stack sample on macOS or the kernel wait channel
// on Linux). pid is the host the test expects; the hosts found serving this
// home are described too.
func (f *Fixture) Diagnose(pid int, lastErr error) string {
	var b strings.Builder
	fmt.Fprintf(&b, "last error: %v\n", lastErr)
	pids, err := f.hostPIDs()
	fmt.Fprintf(&b, "expected host pid %d alive=%v; hosts serving this home: %v (err=%v)\n", pid, Alive(pid), pids, err)
	if pid > 0 && !slices.Contains(pids, pid) {
		pids = append([]int{pid}, pids...)
	}
	socket := claudehost.SocketPath(f.Home)
	if info, err := os.Stat(socket); err != nil {
		fmt.Fprintf(&b, "socket %s: %v\n", socket, err)
	} else {
		fmt.Fprintf(&b, "socket %s: mode %s\n", socket, info.Mode())
	}
	for _, pid := range pids {
		id := strconv.Itoa(pid)
		section(&b, "ps "+id, "ps", "-p", id, "-o", "pid=,ppid=,stat=,etime=,wchan=,command=")
		section(&b, "lsof "+id, "lsof", "-nP", "-p", id)
		if !f.isHost(commandLine(pid)) {
			continue
		}
		fmt.Fprintf(&b, "--- node report %s\n%s\n", id, f.nodeReport(pid))
		if runtime.GOOS == "darwin" {
			path := filepath.Join(f.Home, "host-"+id+".sample.txt")
			_, err := command("sample", id, "1", "-file", path)
			sample, _ := os.ReadFile(path)
			sample, _, _ = bytes.Cut(sample, []byte("Binary Images:"))
			fmt.Fprintf(&b, "--- sample %s (err=%v)\n%s\n", id, err, head(sample, 32<<10))
		} else {
			for _, name := range []string{"status", "wchan", "stack"} {
				data, err := os.ReadFile(filepath.Join("/proc", id, name))
				fmt.Fprintf(&b, "--- /proc/%s/%s (err=%v)\n%s\n", id, name, err, tail(data, 4<<10))
			}
		}
	}
	data, err := os.ReadFile(filepath.Join(claudehost.StateDir(f.Home), "host.log"))
	fmt.Fprintf(&b, "--- host.log (err=%v)\n%s\n", err, tail(data, 16<<10))
	return b.String()
}

func (f *Fixture) reportDir() string { return filepath.Join(f.Home, "node-reports") }

// nodeReport asks a host for Node's diagnostic report, which holds its
// JavaScript stack and open libuv handles, and returns those parts. Only a
// host started for this home handles the signal; it would end any other
// process, so the caller checks the pid is still that host. A stopped host
// cannot write one.
func (f *Fixture) nodeReport(pid int) string {
	if err := syscall.Kill(pid, syscall.SIGUSR2); err != nil {
		return fmt.Sprintf("signal: %v", err)
	}
	pattern := filepath.Join(f.reportDir(), fmt.Sprintf("report.*.%d.*.json", pid))
	for deadline := time.Now().Add(5 * time.Second); time.Now().Before(deadline); time.Sleep(100 * time.Millisecond) {
		paths, _ := filepath.Glob(pattern)
		if len(paths) == 0 {
			continue
		}
		data, err := os.ReadFile(paths[len(paths)-1])
		if err != nil {
			return err.Error()
		}
		var report struct {
			JavaScriptStack json.RawMessage `json:"javascriptStack"`
			Libuv           json.RawMessage `json:"libuv"`
		}
		if err := json.Unmarshal(data, &report); err != nil {
			continue
		}
		out, _ := json.MarshalIndent(report, "", "  ")
		return string(head(out, 32<<10))
	}
	return "no report within 5s"
}

func section(b *strings.Builder, title, name string, args ...string) {
	output, err := command(name, args...)
	fmt.Fprintf(b, "--- %s (err=%v)\n%s\n", title, err, head(output, 16<<10))
}

func command(name string, args ...string) ([]byte, error) {
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	return exec.CommandContext(ctx, name, args...).CombinedOutput()
}

func head(data []byte, limit int) []byte {
	if len(data) > limit {
		return data[:limit]
	}
	return data
}

func tail(data []byte, limit int) []byte {
	if len(data) > limit {
		return data[len(data)-limit:]
	}
	return data
}

func Alive(pid int) bool { return pid > 0 && syscall.Kill(pid, 0) == nil }

// Leaving is the leaving generation host lists for the session, as the daemon
// reads it before a release.
func Leaving(t *testing.T, host claudehost.Client, sessionID string) int {
	t.Helper()
	listing, err := host.Own(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	for _, session := range listing.Sessions {
		if session.SessionID == sessionID {
			return session.Leaving
		}
	}
	return 0
}
