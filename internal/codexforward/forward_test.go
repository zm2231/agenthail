package codexforward

import (
	"bufio"
	"context"
	"errors"
	"fmt"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/gorilla/websocket"
	"github.com/zm2231/agenthail/internal/codextest"
)

type logLines struct {
	mu    sync.Mutex
	lines []string
}

func (l *logLines) printf(format string, args ...any) {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.lines = append(l.lines, fmt.Sprintf(format, args...))
}

func (l *logLines) count(substring string) int {
	l.mu.Lock()
	defer l.mu.Unlock()
	n := 0
	for _, line := range l.lines {
		if strings.Contains(line, substring) {
			n++
		}
	}
	return n
}

func waitFor(t *testing.T, what string, done func() bool) {
	t.Helper()
	deadline := time.Now().Add(5 * time.Second)
	for !done() {
		if time.Now().After(deadline) {
			t.Fatalf("timed out waiting for %s", what)
		}
		time.Sleep(10 * time.Millisecond)
	}
}

func startForward(t *testing.T, statePath, socket string, logs *logLines) (*Forward, func()) {
	t.Helper()
	ctx, cancel := context.WithCancel(context.Background())
	forward := New(statePath, socket, nil, logs.printf)
	stopped := make(chan struct{})
	go func() {
		defer close(stopped)
		forward.Run(ctx)
	}()
	stop := func() {
		cancel()
		<-stopped
	}
	t.Cleanup(stop)
	waitFor(t, "the forward to serve", func() bool { serving, _ := forward.Serving(); return serving })
	return forward, stop
}

func initialize(t *testing.T, url string) *websocket.Conn {
	t.Helper()
	conn, _, err := websocket.DefaultDialer.Dial(url, nil)
	if err != nil {
		t.Fatalf("dial %s: %v", url, err)
	}
	if err := conn.WriteJSON(map[string]any{"id": 1, "method": "initialize", "params": map[string]any{"clientInfo": map[string]any{"name": "Codex Desktop"}}}); err != nil {
		t.Fatal(err)
	}
	var response map[string]any
	_ = conn.SetReadDeadline(time.Now().Add(5 * time.Second))
	if err := conn.ReadJSON(&response); err != nil || response["id"] != float64(1) {
		t.Fatalf("initialize through the forward: %v %v", response, err)
	}
	_ = conn.SetReadDeadline(time.Time{})
	return conn
}

func rawStatus(t *testing.T, port int, request string) int {
	t.Helper()
	conn, err := net.Dial("tcp", fmt.Sprintf("127.0.0.1:%d", port))
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	if _, err := conn.Write([]byte(request)); err != nil {
		t.Fatal(err)
	}
	response, err := http.ReadResponse(bufio.NewReader(conn), nil)
	if err != nil {
		t.Fatal(err)
	}
	return response.StatusCode
}

func TestForwardCarriesDesktopToTheDaemonAndRefusesEverythingElse(t *testing.T) {
	home := codextest.Home(t)
	daemon := codextest.Serve(t, home, nil)
	statePath := filepath.Join(t.TempDir(), "forward.json")
	logs := &logLines{}
	forward, _ := startForward(t, statePath, codextest.SocketPath(home), logs)
	state, err := Load(statePath)
	if err != nil {
		t.Fatal(err)
	}
	if info, err := os.Stat(statePath); err != nil || info.Mode().Perm() != 0o600 {
		t.Fatalf("state file mode: %v %v", info, err)
	}
	if err := Probe(context.Background(), state); err != nil {
		t.Fatalf("probe: %v", err)
	}
	conn := initialize(t, state.URL())
	waitFor(t, "a live connection", func() bool { return forward.Active() == 1 })
	if calls := daemon.Calls("initialize"); len(calls) != 1 {
		t.Fatalf("daemon saw %d initialize calls, want only Desktop's", len(calls))
	}
	_ = conn.Close()
	waitFor(t, "the connection to end", func() bool { return forward.Active() == 0 })

	upgrade := "Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
	host := fmt.Sprintf("127.0.0.1:%d", state.Port)
	for name, request := range map[string]string{
		"wrong path":   "GET /rpc HTTP/1.1\r\nHost: " + host + "\r\n" + upgrade,
		"other host":   "GET /" + state.Secret + " HTTP/1.1\r\nHost: evil.example\r\n" + upgrade,
		"no upgrade":   "GET /" + state.Secret + " HTTP/1.1\r\nHost: " + host + "\r\n\r\n",
		"not GET":      "POST /" + state.Secret + " HTTP/1.1\r\nHost: " + host + "\r\n" + upgrade,
		"wrong path 2": "GET /" + state.Secret + "x HTTP/1.1\r\nHost: " + host + "\r\n" + upgrade,
		"encoded path": "GET /" + fmt.Sprintf("%%%02X", state.Secret[0]) + state.Secret[1:] + " HTTP/1.1\r\nHost: " + host + "\r\n" + upgrade,
		"with a query": "GET /" + state.Secret + "?x=1 HTTP/1.1\r\nHost: " + host + "\r\n" + upgrade,
	} {
		if status := rawStatus(t, state.Port, request); status != http.StatusForbidden {
			t.Fatalf("%s: status %d, want 403", name, status)
		}
	}
	if n := logs.count("without the secret path"); n != 1 {
		t.Fatalf("four wrong-path refusals logged %d lines, want 1: %v", n, logs.lines)
	}
	if calls := daemon.Calls("initialize"); len(calls) != 1 {
		t.Fatalf("a refused request reached the daemon: %d initialize calls", len(calls))
	}
}

func TestDesktopRedialsTheSameURLAcrossDaemonAndForwardRestarts(t *testing.T) {
	home := codextest.Home(t)
	crash := func(method string, _ map[string]any) map[string]any {
		if method == "crash" {
			return map[string]any{"drop": true}
		}
		return nil
	}
	daemon := codextest.Serve(t, home, crash)
	statePath := filepath.Join(t.TempDir(), "forward.json")
	_, stopForward := startForward(t, statePath, codextest.SocketPath(home), &logLines{})
	state, err := Load(statePath)
	if err != nil {
		t.Fatal(err)
	}
	conn := initialize(t, state.URL())

	daemon.Stop()
	if err := conn.WriteJSON(map[string]any{"id": 2, "method": "crash"}); err != nil {
		t.Fatal(err)
	}
	_ = conn.SetReadDeadline(time.Now().Add(5 * time.Second))
	if _, _, err := conn.ReadMessage(); err == nil || isTimeout(err) {
		t.Fatalf("Desktop's connection outlived the daemon behind the forward: %v", err)
	}
	_ = conn.Close()
	codextest.Serve(t, home, nil)
	_ = initialize(t, state.URL()).Close()

	stopForward()
	startForward(t, statePath, codextest.SocketPath(home), &logLines{})
	again, err := Load(statePath)
	if err != nil || again != state {
		t.Fatalf("restarted forward recorded %+v, want the URL Desktop holds %+v (%v)", again, state, err)
	}
	_ = initialize(t, state.URL()).Close()
}

func TestForwardWaitsForItsRecordedPortInsteadOfMoving(t *testing.T) {
	restore := retryInterval
	retryInterval = 20 * time.Millisecond
	t.Cleanup(func() { retryInterval = restore })
	held, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	port := held.Addr().(*net.TCPAddr).Port
	statePath := filepath.Join(t.TempDir(), "forward.json")
	secret, _ := newSecret()
	if err := save(statePath, State{Port: port, Secret: secret}); err != nil {
		t.Fatal(err)
	}
	logs := &logLines{}
	ctx, cancel := context.WithCancel(context.Background())
	forward := New(statePath, filepath.Join(t.TempDir(), "none.sock"), nil, logs.printf)
	stopped := make(chan struct{})
	go func() {
		defer close(stopped)
		forward.Run(ctx)
	}()
	t.Cleanup(func() {
		cancel()
		<-stopped
	})
	waitFor(t, "the held port to be reported", func() bool {
		_, problem := forward.Serving()
		return strings.Contains(problem, fmt.Sprintf("port %d", port))
	})
	time.Sleep(100 * time.Millisecond)
	if n := logs.count("in use"); n != 1 {
		t.Fatalf("held port logged %d times, want once: %v", n, logs.lines)
	}
	_ = held.Close()
	waitFor(t, "the forward to take its port back", func() bool { serving, _ := forward.Serving(); return serving })
	if state, err := Load(statePath); err != nil || state.Port != port {
		t.Fatalf("state=%+v err=%v, want port %d kept", state, err, port)
	}
}

func isTimeout(err error) bool {
	var netErr net.Error
	return errors.As(err, &netErr) && netErr.Timeout()
}

func TestStoppingTheForwardDoesNotWaitOnAStuckDaemonStart(t *testing.T) {
	home := codextest.Home(t)
	release := make(chan struct{})
	t.Cleanup(func() { close(release) })
	stuck := func(context.Context) error {
		<-release
		return nil
	}
	statePath := filepath.Join(t.TempDir(), "forward.json")
	ctx, cancel := context.WithCancel(context.Background())
	forward := New(statePath, codextest.SocketPath(home), stuck, (&logLines{}).printf)
	stopped := make(chan struct{})
	go func() {
		defer close(stopped)
		forward.Run(ctx)
	}()
	waitFor(t, "the forward to serve", func() bool { serving, _ := forward.Serving(); return serving })
	state, err := Load(statePath)
	if err != nil {
		t.Fatal(err)
	}
	desktop, err := net.Dial("tcp", fmt.Sprintf("127.0.0.1:%d", state.Port))
	if err != nil {
		t.Fatal(err)
	}
	defer desktop.Close()
	request := "GET /" + state.Secret + " HTTP/1.1\r\nHost: " + fmt.Sprintf("127.0.0.1:%d", state.Port) + "\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
	if _, err := desktop.Write([]byte(request)); err != nil {
		t.Fatal(err)
	}
	time.Sleep(50 * time.Millisecond)
	cancel()
	select {
	case <-stopped:
	case <-time.After(2 * time.Second):
		t.Fatal("the forward waited on a stuck daemon start to stop")
	}
	_ = desktop.SetReadDeadline(time.Now().Add(2 * time.Second))
	if _, err := desktop.Read(make([]byte, 1)); err == nil || isTimeout(err) {
		t.Fatalf("Desktop's connection stayed open after the forward stopped: %v", err)
	}
}
