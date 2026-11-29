package main

import (
	"bufio"
	"context"
	"encoding/json"
	"errors"
	"net"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"syscall"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/acphost"
)

const (
	fakeACPVersion = "harness-test"
	fakeACPMarker  = "start-acp-host"
	stuckACPEnv    = "IOS_LIVE_HARNESS_STUCK_ACP"
)

// fakeDaemon stands in for `agenthail daemon-run`: it serves the dashboard
// port its HOME's dashboard.json names until it is stopped, and starts the
// ACP host first when its HOME holds fakeACPMarker.
func fakeDaemon() {
	home := os.Getenv("HOME")
	if _, err := os.Stat(filepath.Join(home, ".agenthail", fakeACPMarker)); err == nil {
		self, err := os.Executable()
		must(err)
		manager := &acphost.Manager{Home: home, Version: fakeACPVersion, Binary: func() (string, error) { return self, nil }, Env: os.Environ()}
		must(manager.Ensure(context.Background()))
	}
	data, err := os.ReadFile(filepath.Join(home, ".agenthail", "dashboard.json"))
	must(err)
	var config struct{ Listen string }
	must(json.Unmarshal(data, &config))
	listener, err := net.Listen("tcp", config.Listen)
	must(err)
	must(http.Serve(listener, http.NotFoundHandler()))
}

func newTestHarness(t *testing.T) *harness {
	t.Helper()
	h, err := newHarness(os.Args[0], 1)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(h.cleanup)
	return h
}

func TestNoControlCommandStartsAHostOnceShutdownBegins(t *testing.T) {
	h := newTestHarness(t)
	ctx := context.Background()
	if err := h.start(ctx, "127.0.0.1:0"); err != nil {
		t.Fatal(err)
	}
	h.shutdown()

	response := httptest.NewRecorder()
	h.controlHandler(ctx).ServeHTTP(response, httptest.NewRequest(http.MethodPost, "/hosts/0/start", nil))
	if response.Code != http.StatusServiceUnavailable {
		t.Errorf("start after shutdown answered %d: %s", response.Code, response.Body)
	}
	if h.hosts[0].running() {
		h.hosts[0].stop()
		t.Fatal("a host started after shutdown, where neither the watcher nor cleanup would see it")
	}
}

func TestShutdownStopsEveryACPHostAHostStarted(t *testing.T) {
	h := newTestHarness(t)
	host := h.hosts[0]
	if err := os.WriteFile(filepath.Join(host.home, ".agenthail", fakeACPMarker), nil, 0o600); err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	if err := h.start(ctx, "127.0.0.1:0"); err != nil {
		t.Fatal(err)
	}
	hello, err := acphost.Client{Home: host.home}.Hello(ctx)
	if err != nil || hello.PID <= 0 {
		t.Fatalf("the host's daemon started no ACP host: %+v %v", hello, err)
	}
	stuck := exec.Command(os.Args[0], "acp-host")
	stuck.Dir = host.home
	stuck.Env = append(os.Environ(), stuckACPEnv+"=1")
	stuck.SysProcAttr = &syscall.SysProcAttr{Setsid: true}
	ready, err := stuck.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := stuck.Start(); err != nil {
		t.Fatal(err)
	}
	stuckExited := make(chan struct{})
	go func() { stuck.Wait(); close(stuckExited) }()
	if line, err := bufio.NewReader(ready).ReadString('\n'); err != nil || line != "ready\n" {
		t.Fatalf("the stuck ACP host never said it ignores SIGTERM: %q %v", line, err)
	}
	if err := stuck.Process.Signal(syscall.SIGTERM); err != nil {
		t.Fatal(err)
	}
	select {
	case <-stuckExited:
		t.Fatal("the stuck ACP host exited on SIGTERM, so shutdown's SIGKILL would go untested")
	case <-time.After(200 * time.Millisecond):
	}
	found, err := findACPHosts(host.root)
	if err != nil || len(found) != 2 {
		t.Fatalf("expected the serving and the stuck ACP host, found %v %v", found, err)
	}
	h.shutdown()
	select {
	case <-stuckExited:
	case <-time.After(time.Second):
		stuck.Process.Kill()
		t.Error("the stuck ACP host was still running after shutdown")
	}
	if !gone(hello.PID, 2*time.Second) {
		syscall.Kill(hello.PID, syscall.SIGKILL)
		t.Errorf("the serving ACP host %d was still running after shutdown", hello.PID)
	}
	if violations := h.watch.violations(); len(violations) > 0 {
		t.Errorf("stopping the ACP hosts was reported as a failure: %v", violations)
	}
}

func gone(pid int, within time.Duration) bool {
	deadline := time.Now().Add(within)
	for {
		if err := syscall.Kill(pid, 0); errors.Is(err, syscall.ESRCH) {
			return true
		}
		if time.Now().After(deadline) {
			return false
		}
		time.Sleep(20 * time.Millisecond)
	}
}

func TestTheTrapPortStaysHeldByTheHarnessForTheWholeRun(t *testing.T) {
	h := newTestHarness(t)
	address := h.trap.Addr().String()
	if listener, err := net.Listen("tcp", address); err == nil {
		listener.Close()
		t.Fatalf("another process could take the hosts' Codex and push relay port %s", address)
	}
	conn, err := net.Dial("tcp", address)
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	if n, err := conn.Read(make([]byte, 1)); n != 0 || err == nil {
		t.Fatalf("the trap port answered: %d bytes, %v", n, err)
	}
}
