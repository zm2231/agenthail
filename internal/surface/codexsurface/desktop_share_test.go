package codexsurface

import (
	"context"
	"errors"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/zm2231/agenthail/internal/codexforward"
	"github.com/zm2231/agenthail/internal/codextest"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/surfacetest"
)

func TestSharedDesktopSendsEveryConversationOverTheDaemonSocket(t *testing.T) {
	for _, test := range []struct {
		name          string
		desktopServer string
		want          string
	}{
		{name: "Desktop on the daemon", desktopServer: "4242", want: codexTransportManaged},
		{name: "Desktop on its own app-server", desktopServer: "1111", want: codexTransportDesktop},
	} {
		t.Run(test.name, func(t *testing.T) {
			daemon := startManagedCodex(t, func(method string, _ map[string]any) map[string]any {
				if method == "server/diagnostics" {
					return map[string]any{"gauges": []any{}, "process": map[string]any{"id": 4242}}
				}
				return nil
			})
			daemon.AddThread(codextest.Thread{ID: managedThreadID, Originator: codexDesktopOriginator})
			desktop := startDesktopBridge(t, func(method string) string {
				switch method {
				case "server/diagnostics":
					return `{"result":{"gauges":[],"process":{"id":` + test.desktopServer + `}}}`
				case "thread/loaded/list":
					return `{"result":{"data":["` + managedThreadID + `"]}}`
				case "thread/read":
					return `{"result":{"thread":{"id":"` + managedThreadID + `","originator":"Codex Desktop","status":{"type":"idle"}}}}`
				case "turn/start":
					return `{"result":{"turn":{"id":"desktop-turn"}}}`
				}
				return ""
			})
			codex := surfacetest.InDaemon(NewCodex(desktop.URL))
			codex.managed = true
			session, err := codex.Resolve(context.Background(), managedThreadID)
			if err != nil || session == nil {
				t.Fatalf("resolve: %+v %v", session, err)
			}
			if session.Transport != test.want {
				t.Fatalf("transport=%q want %q", session.Transport, test.want)
			}
			if test.want != codexTransportManaged {
				return
			}
			if _, err := codex.Send(context.Background(), session, "hello"); err != nil {
				t.Fatalf("send: %v", err)
			}
			if len(daemon.Calls("turn/start")) != 1 || slices.Contains(desktop.Methods(), "turn/start") {
				t.Fatalf("turn/start reached daemon %d times, Desktop %v", len(daemon.Calls("turn/start")), desktop.Methods())
			}
		})
	}
}

func desktopForwardHere(t *testing.T, userAgent string) (*Codex, string) {
	t.Helper()
	restoreRuns, restoreAccount := codexDesktopRunsHere, codexAccountHome
	t.Cleanup(func() { codexDesktopRunsHere, codexAccountHome = restoreRuns, restoreAccount })
	account := t.TempDir()
	codexDesktopRunsHere = true
	codexAccountHome = func() string { return account }
	startManagedCodex(t, func(method string, _ map[string]any) map[string]any {
		if method == "initialize" {
			return map[string]any{"userAgent": userAgent}
		}
		return nil
	})
	codex := isolatedManagedRuntime(t)
	codex.home.State = filepath.Join(account, ".agenthail")
	return codex, codex.home.DesktopForwardState()
}

func TestScratchAgenthailStateNeverServesTheDesktopForward(t *testing.T) {
	codex, _ := desktopForwardHere(t, "codex_cli_rs/0.177.4")
	if !codex.ServesDesktopForward() {
		t.Fatal("the account's own state does not serve the forward")
	}
	codex.home.State = t.TempDir()
	if codex.ServesDesktopForward() {
		t.Fatal("a daemon under a scratch HOME would set the person's launchd environment")
	}
}

func TestSharedDesktopURLNeedsADaemonDesktopAcceptsAndAServingForward(t *testing.T) {
	codex, _ := desktopForwardHere(t, "codex_cli_rs/0.140.2 (Mac OS 15.5.0; arm64)")
	if _, err := codex.SharedDesktopURL(context.Background()); err == nil || !strings.Contains(err.Error(), "0.140.2") || !strings.Contains(err.Error(), "0.141.0") {
		t.Fatalf("an old daemon: %v", err)
	}

	codex, statePath := desktopForwardHere(t, "codex_cli_rs/0.177.4 (Mac OS 15.5.0; arm64)")
	if _, err := codex.SharedDesktopURL(context.Background()); !errors.Is(err, codexforward.ErrNoState) {
		t.Fatalf("no forward yet: %v", err)
	}
	ctx, cancel := context.WithCancel(context.Background())
	forward := codexforward.New(statePath, codex.home.ControlSocket(), nil, t.Logf)
	done := make(chan struct{})
	go func() {
		defer close(done)
		forward.Run(ctx)
	}()
	t.Cleanup(func() {
		cancel()
		<-done
	})
	var url string
	var err error
	for range 200 {
		if url, err = codex.SharedDesktopURL(context.Background()); err == nil {
			break
		}
	}
	state, loadErr := codexforward.Load(statePath)
	if err != nil || loadErr != nil || url != state.URL() || !strings.HasPrefix(url, "ws://127.0.0.1:") {
		t.Fatalf("url=%q err=%v state=%+v loadErr=%v", url, err, state, loadErr)
	}
}

func TestDoctorSaysASharedDesktopIsReachedOverTheDaemonSocket(t *testing.T) {
	startManagedCodex(t, func(method string, _ map[string]any) map[string]any {
		if method == "server/diagnostics" {
			return map[string]any{"gauges": []any{}, "process": map[string]any{"id": 4242}}
		}
		return nil
	})
	codex := surfacetest.InDaemon(NewCodex(desktopAnsweringDiagnostics(t, "4242")))
	codex.managed = true
	status := codex.RuntimeStatus(context.Background())
	if status.AppServer == nil || status.AppServer.Mode != surface.AppServerShared || !strings.Contains(status.Detail, "daemon's socket") {
		t.Fatalf("status=%+v", status)
	}
}

func TestSharedDesktopCreatesConversationsOnTheDaemon(t *testing.T) {
	daemon := startManagedCodex(t, func(method string, _ map[string]any) map[string]any {
		if method == "server/diagnostics" {
			return map[string]any{"gauges": []any{}, "process": map[string]any{"id": 4242}}
		}
		return nil
	})
	desktop := startDesktopBridge(t, func(method string) string {
		if method == "server/diagnostics" {
			return `{"result":{"gauges":[],"process":{"id":4242}}}`
		}
		return ""
	})
	codex := surfacetest.InDaemon(NewCodex(desktop.URL))
	codex.managed = true
	session, _, err := codex.StartSession(context.Background(), surface.SessionStartOptions{Message: "Build the release", Cwd: "/tmp/project"})
	if err != nil {
		t.Fatal(err)
	}
	if session.Transport != codexTransportManaged || len(daemon.Calls("thread/start")) != 1 || slices.Contains(desktop.Methods(), "thread/start") {
		t.Fatalf("session=%+v daemon=%v desktop=%v", session, daemon.Methods(), desktop.Methods())
	}
}

func TestDesktopWithoutItsDebuggingPortSharesThroughTheForward(t *testing.T) {
	for _, test := range []struct {
		name        string
		installed   bool
		connections int
		want        string
	}{
		{name: "Desktop connected through the forward", connections: 1, want: codexTransportManaged},
		{name: "Desktop connected through the forward from its standard install", installed: true, connections: 1, want: codexTransportManaged},
		{name: "no Desktop on the forward", connections: 0, want: codexTransportReadOnly},
		{name: "no Desktop on the forward though it is installed", installed: true, connections: 0, want: codexTransportReadOnly},
	} {
		t.Run(test.name, func(t *testing.T) {
			restoreRuns := codexDesktopRunsHere
			t.Cleanup(func() { codexDesktopRunsHere = restoreRuns })
			codexDesktopRunsHere = true
			isolateCodexInstalls(t, test.installed)
			daemon := startManagedCodex(t, nil)
			daemon.AddThread(codextest.Thread{ID: managedThreadID, Originator: codexDesktopOriginator})
			installStandaloneCodex(t, daemon.Home, "#!/bin/sh\nprintf '{\"status\":\"running\",\"backend\":\"launchd\"}'\n")
			codex := isolatedManagedRuntime(t)
			codex.SetDesktopConnections(func() int { return test.connections })
			session, err := codex.Resolve(context.Background(), managedThreadID)
			if err != nil || session == nil || session.Transport != test.want {
				t.Fatalf("session=%+v err=%v, want transport %q", session, err, test.want)
			}
			status := codex.RuntimeStatus(context.Background())
			shared := status.AppServer != nil && status.AppServer.Mode == surface.AppServerShared
			if shared != (test.connections > 0) {
				t.Fatalf("status=%+v", status)
			}
		})
	}
}

func TestDesktopOnAnotherRouteToTheDaemonIsSharedThoughTheForwardHasNoConnection(t *testing.T) {
	startManagedCodex(t, func(method string, _ map[string]any) map[string]any {
		if method == "server/diagnostics" {
			return map[string]any{"gauges": []any{}, "process": map[string]any{"id": 4242}}
		}
		return nil
	})
	codex := surfacetest.InDaemon(NewCodex(desktopAnsweringDiagnostics(t, "4242")))
	codex.managed = true
	codex.SetDesktopConnections(func() int { return 0 })
	status := codex.RuntimeStatus(context.Background())
	if status.AppServer == nil || status.AppServer.Mode != surface.AppServerShared {
		t.Fatalf("status=%+v, want shared from the process comparison", status)
	}
}

func fakeProcesses(t *testing.T, ps string) {
	t.Helper()
	isolateCodexInstalls(t, false)
	apps := t.TempDir()
	CodexDesktopExecutables = []string{filepath.Join(apps, "ChatGPT.app", "Contents", "MacOS", "ChatGPT")}
	restoreList := listProcesses
	t.Cleanup(func() { listProcesses = restoreList })
	listProcesses = func() string { return strings.ReplaceAll(ps, "/Applications/", apps+"/") }
}

func TestDoctorSaysADesktopStuckWithoutAnAppServerMustBeReopened(t *testing.T) {
	desktop := "  700     1    02:10 /Applications/ChatGPT.app/Contents/MacOS/ChatGPT --no-first-run\n  701   700    02:09 /Applications/ChatGPT.app/Contents/Frameworks/ChatGPT Helper (Renderer).app/Contents/MacOS/ChatGPT Helper (Renderer) --type=renderer\n"
	justOpened := "  700     1    00:04 /Applications/ChatGPT.app/Contents/MacOS/ChatGPT\n"
	privateChild := "  702   700 1-02:00:09 /Applications/ChatGPT.app/Contents/Resources/codex app-server --listen stdio://\n"
	for _, test := range []struct {
		name        string
		ps          string
		connections int
		stranded    bool
	}{
		{name: "no app-server and nothing through the forward", ps: desktop, stranded: true},
		{name: "Desktop runs its own app-server", ps: desktop + privateChild},
		{name: "Desktop is connected through the forward", ps: desktop, connections: 1},
		{name: "Desktop is not running", ps: "  9     1    10:00 /usr/sbin/cron\n"},
		{name: "Desktop opened seconds ago", ps: justOpened},
	} {
		t.Run(test.name, func(t *testing.T) {
			codex, _ := desktopForwardHere(t, "codex_cli_rs/0.177.4")
			fakeProcesses(t, test.ps)
			codex.SetDesktopConnections(func() int { return test.connections })
			status := codex.RuntimeStatus(context.Background())
			stranded := status.AppServer != nil && status.AppServer.Mode == surface.AppServerStranded
			if stranded != test.stranded {
				t.Fatalf("stranded=%v want %v: %+v", stranded, test.stranded, status)
			}
			if test.stranded && !slices.ContainsFunc(status.Notes, func(note surface.RuntimeNote) bool {
				return note.Remediation == "quit Codex and open it again"
			}) {
				t.Fatalf("notes=%+v", status.Notes)
			}
		})
	}
}
