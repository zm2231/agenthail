package codexforward

import (
	"context"
	"errors"
	"net"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/codextest"
)

type fakeLaunchd struct {
	mu  sync.Mutex
	env map[string]string
}

func (f *fakeLaunchd) run(args ...string) (string, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	switch args[0] {
	case "getenv":
		return f.env[args[1]] + "\n", nil
	case "setenv":
		f.env[args[1]] = args[2]
	case "unsetenv":
		delete(f.env, args[1])
	}
	return "", nil
}

func (f *fakeLaunchd) url() string {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.env[DesktopURLEnv]
}

func TestNewDesktopLaunchesGetTheSharedURLOnlyWhileDesktopCanUseIt(t *testing.T) {
	home := codextest.Home(t)
	codextest.Serve(t, home, nil)
	statePath := filepath.Join(t.TempDir(), "forward.json")
	forward, stopForward := startForward(t, statePath, codextest.SocketPath(home), &logLines{})
	state, err := Load(statePath)
	if err != nil {
		t.Fatal(err)
	}
	launchd := &fakeLaunchd{env: map[string]string{}}
	var gateErr atomic.Pointer[error]
	gate := func(context.Context) error {
		if err := gateErr.Load(); err != nil {
			return *err
		}
		return nil
	}
	keeper := NewEnvKeeper(forward, DesktopEnv{launchctl: launchd.run}, gate, 10*time.Millisecond, (&logLines{}).printf)
	ctx, cancel := context.WithCancel(context.Background())
	done := make(chan struct{})
	go func() {
		defer close(done)
		keeper.Run(ctx)
	}()
	t.Cleanup(func() {
		cancel()
		<-done
	})
	waitFor(t, "the URL in launchd", func() bool { return launchd.url() == state.URL() })

	tooOld := errors.New("Codex's app-server daemon is 0.140.0")
	gateErr.Store(&tooOld)
	waitFor(t, "the URL to leave launchd", func() bool { return launchd.url() == "" })
	if status := keeper.Status(); status.Set || status.Problem != tooOld.Error() {
		t.Fatalf("status=%+v", status)
	}
	gateErr.Store(nil)
	waitFor(t, "the URL back in launchd", func() bool { return launchd.url() == state.URL() })

	stopForward()
	time.Sleep(100 * time.Millisecond)
	if launchd.url() != state.URL() {
		t.Fatal("a forward that stopped with no problem took the URL out of launchd; launchd restarts the daemon on it")
	}
}

func TestAForwardThatCannotHoldItsPortTakesTheURLOutOfLaunchd(t *testing.T) {
	restore := retryInterval
	retryInterval = 20 * time.Millisecond
	t.Cleanup(func() { retryInterval = restore })
	held, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	defer held.Close()
	statePath := filepath.Join(t.TempDir(), "forward.json")
	secret, _ := newSecret()
	state := State{Port: held.Addr().(*net.TCPAddr).Port, Secret: secret}
	if err := save(statePath, state); err != nil {
		t.Fatal(err)
	}
	launchd := &fakeLaunchd{env: map[string]string{DesktopURLEnv: state.URL()}}
	forward := New(statePath, filepath.Join(t.TempDir(), "none.sock"), nil, (&logLines{}).printf)
	keeper := NewEnvKeeper(forward, DesktopEnv{launchctl: launchd.run}, func(context.Context) error { return nil }, 10*time.Millisecond, (&logLines{}).printf)
	ctx, cancel := context.WithCancel(context.Background())
	var loops sync.WaitGroup
	loops.Go(func() { keeper.Run(ctx) })
	time.Sleep(50 * time.Millisecond)
	if launchd.url() != state.URL() {
		t.Fatal("the keeper took the URL out before the forward tried its port")
	}
	loops.Go(func() { forward.Run(ctx) })
	t.Cleanup(func() {
		cancel()
		loops.Wait()
	})
	waitFor(t, "the URL to leave launchd", func() bool { return launchd.url() == "" })
	if status := keeper.Status(); status.Set || !strings.Contains(status.Problem, "in use") {
		t.Fatalf("status=%+v", status)
	}
}

func TestEnvKeeperLeavesTheURLSetWhenTheDaemonShutsDown(t *testing.T) {
	home := codextest.Home(t)
	codextest.Serve(t, home, nil)
	statePath := filepath.Join(t.TempDir(), "forward.json")
	forward, _ := startForward(t, statePath, codextest.SocketPath(home), &logLines{})
	launchd := &fakeLaunchd{env: map[string]string{}}
	keeper := NewEnvKeeper(forward, DesktopEnv{launchctl: launchd.run}, func(context.Context) error { return nil }, time.Hour, (&logLines{}).printf)
	ctx, cancel := context.WithCancel(context.Background())
	done := make(chan struct{})
	go func() {
		defer close(done)
		keeper.Run(ctx)
	}()
	waitFor(t, "the URL in launchd", func() bool { return launchd.url() != "" })
	cancel()
	<-done
	if launchd.url() == "" {
		t.Fatal("shutdown removed the URL; a Desktop launched before launchd restarts the daemon would run its own app-server")
	}
}

func TestDesktopConnectingWhileTheDaemonIsStoppedStartsIt(t *testing.T) {
	home := codextest.Home(t)
	var starts atomic.Int32
	ensure := func(context.Context) error {
		starts.Add(1)
		codextest.Serve(t, home, nil)
		return nil
	}
	statePath := filepath.Join(t.TempDir(), "forward.json")
	ctx, cancel := context.WithCancel(context.Background())
	forward := New(statePath, codextest.SocketPath(home), ensure, (&logLines{}).printf)
	stopped := make(chan struct{})
	go func() {
		defer close(stopped)
		forward.Run(ctx)
	}()
	t.Cleanup(func() {
		cancel()
		<-stopped
	})
	waitFor(t, "the forward to serve", func() bool { serving, _ := forward.Serving(); return serving })
	state, err := Load(statePath)
	if err != nil {
		t.Fatal(err)
	}
	_ = initialize(t, state.URL()).Close()
	_ = initialize(t, state.URL()).Close()
	if n := starts.Load(); n != 1 {
		t.Fatalf("started the daemon %d times, want once", n)
	}
}
