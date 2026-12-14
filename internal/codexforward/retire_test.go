package codexforward

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/gorilla/websocket"
	"github.com/zm2231/agenthail/internal/codextest"
)

type fakeLaunchctl struct {
	mu     sync.Mutex
	calls  []string
	loaded bool
	plist  string
}

func (f *fakeLaunchctl) run(args ...string) (string, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.calls = append(f.calls, strings.Join(args, " "))
	switch args[0] {
	case "print":
		if !f.loaded {
			return "Could not find service", errors.New("exit status 113")
		}
		return "{\n\tpath = " + f.plist + "\n\tstate = running\n}", nil
	case "bootout":
		f.loaded = false
	}
	return "", nil
}

func (f *fakeLaunchctl) booted() bool {
	f.mu.Lock()
	defer f.mu.Unlock()
	for _, call := range f.calls {
		if strings.HasPrefix(call, "bootout ") {
			return true
		}
	}
	return false
}

func handMade(t *testing.T) (HandForwarder, *fakeLaunchctl) {
	t.Helper()
	userHome := t.TempDir()
	state := filepath.Join(userHome, ".agenthail")
	plist := filepath.Join(userHome, "Library", "LaunchAgents", handForwarderLabel+".plist")
	for _, dir := range []string{filepath.Dir(plist), filepath.Join(state, "codex-ws")} {
		if err := os.MkdirAll(dir, 0o700); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.WriteFile(plist, []byte("<plist/>"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(state, "codex-ws", "fwd.py"), []byte("pass"), 0o600); err != nil {
		t.Fatal(err)
	}
	launchctl := &fakeLaunchctl{loaded: true, plist: plist}
	hand := NewHandForwarder(userHome, state)
	hand.launchctl = launchctl.run
	return hand, launchctl
}

func TestHandForwarderStaysWhileARunningDesktopMayDependOnIt(t *testing.T) {
	home := codextest.Home(t)
	codextest.Serve(t, home, nil)
	forward, _ := startForward(t, filepath.Join(t.TempDir(), "forward.json"), codextest.SocketPath(home), &logLines{})
	hand, launchctl := handMade(t)
	var desktopRunning atomic.Bool
	desktopRunning.Store(true)
	ctx, cancel := context.WithCancel(context.Background())
	done := make(chan struct{})
	go func() {
		defer close(done)
		RetireHandForwarder(ctx, forward, hand, func() int {
			if desktopRunning.Load() {
				return 4242
			}
			return 0
		}, 10*time.Millisecond, (&logLines{}).printf)
	}()
	t.Cleanup(func() {
		cancel()
		<-done
	})
	time.Sleep(100 * time.Millisecond)
	if launchctl.booted() || !hand.Present() {
		t.Fatal("removed the hand-made forwarder while a Desktop not on the daemon's forward was running")
	}
	desktopRunning.Store(false)
	waitFor(t, "the hand-made forwarder to go", func() bool { return !hand.Present() })
	if !launchctl.booted() {
		t.Fatal("deleted the files but left the agent loaded")
	}
	if _, err := os.Stat(launchctl.plist); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("plist left behind: %v", err)
	}
}

func TestHandForwarderGoesOnceDesktopIsConnectedThroughTheDaemon(t *testing.T) {
	home := codextest.Home(t)
	codextest.Serve(t, home, nil)
	statePath := filepath.Join(t.TempDir(), "forward.json")
	forward, _ := startForward(t, statePath, codextest.SocketPath(home), &logLines{})
	state, err := Load(statePath)
	if err != nil {
		t.Fatal(err)
	}
	desktop, _, err := websocket.DefaultDialer.Dial(state.URL(), nil)
	if err != nil {
		t.Fatal(err)
	}
	defer desktop.Close()
	waitFor(t, "Desktop's connection", func() bool { return forward.Active() == 1 })
	hand, launchctl := handMade(t)
	RetireHandForwarder(context.Background(), forward, hand, func() int { return 4242 }, time.Hour, (&logLines{}).printf)
	if hand.Present() || !launchctl.booted() {
		t.Fatal("kept the hand-made forwarder though Desktop runs through the daemon's forward")
	}
}

func TestHandForwarderUnderAnotherHomeIsNeverTouched(t *testing.T) {
	launchctl := &fakeLaunchctl{loaded: true, plist: "/elsewhere/" + handForwarderLabel + ".plist"}
	hand := NewHandForwarder(t.TempDir(), t.TempDir())
	hand.launchctl = launchctl.run
	if hand.Present() {
		t.Fatal("a scratch home reported the hand-made forwarder")
	}
	if err := hand.Remove(); err != nil || len(launchctl.calls) != 0 {
		t.Fatalf("Remove under a scratch home ran launchctl %v (%v)", launchctl.calls, err)
	}
}
