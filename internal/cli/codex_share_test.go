package cli

import (
	"slices"
	"strings"
	"testing"

	"github.com/zm2231/agenthail/internal/codexforward"
	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/surface"
)

func TestDoctorSaysWhyCodexDesktopIsNotShared(t *testing.T) {
	serving := func(connections int, refusal string, env codexforward.EnvStatus) *daemonapi.CodexDesktopForward {
		return &daemonapi.CodexDesktopForward{
			Forward: &codexforward.Status{Serving: true, DesktopConnections: connections, LastRefusal: refusal},
			Env:     &env,
		}
	}
	private := surface.RuntimeStatus{AppServer: &surface.AppServer{Mode: surface.AppServerPrivate}}
	shared := surface.RuntimeStatus{AppServer: &surface.AppServer{Mode: surface.AppServerShared}}
	for _, test := range []struct {
		name    string
		status  surface.RuntimeStatus
		forward *daemonapi.CodexDesktopForward
		running bool
		want    string
	}{
		{name: "shared", status: shared, forward: serving(1, "", codexforward.EnvStatus{Set: true}), running: true},
		{name: "opened before the address was set", status: private, forward: serving(0, "", codexforward.EnvStatus{Set: true}), running: true, want: "opened before Agenthail set the shared address"},
		{name: "holds an old secret", status: surface.RuntimeStatus{}, forward: serving(0, codexforward.RefusedSecret, codexforward.EnvStatus{Set: true}), running: true, want: "holds an address from before"},
		{name: "daemon too old", status: private, forward: serving(0, "", codexforward.EnvStatus{Problem: "Codex's app-server daemon is 0.140.0"}), running: true, want: "shared one is unavailable: Codex's app-server daemon is 0.140.0"},
		{name: "not running, next launch shares", status: surface.RuntimeStatus{}, forward: serving(0, "", codexforward.EnvStatus{Set: true})},
		{name: "not running, next launch is private", status: surface.RuntimeStatus{}, forward: &daemonapi.CodexDesktopForward{Forward: &codexforward.Status{Problem: "port 51234 on 127.0.0.1 is in use by pid 7 (python3)"}, Env: &codexforward.EnvStatus{}}, want: "New Codex Desktop launches will run their own app-server: Agenthail's forward to Codex's app-server is not serving: port 51234"},
		{name: "no forward on this host", status: private, running: true},
		{name: "stranded is said by the app-server line", status: surface.RuntimeStatus{AppServer: &surface.AppServer{Mode: surface.AppServerStranded}}, forward: serving(0, "", codexforward.EnvStatus{Set: true}), running: true},
	} {
		t.Run(test.name, func(t *testing.T) {
			notes := codexShareNotes(test.status, test.forward, test.running)
			if test.want == "" {
				if len(notes) != 0 {
					t.Fatalf("notes=%+v, want none", notes)
				}
				return
			}
			if len(notes) != 1 || !strings.Contains(notes[0].Message, test.want) {
				t.Fatalf("notes=%+v, want one containing %q", notes, test.want)
			}
		})
	}
}

func TestLaunchGivesCodexDesktopOnlyTheURLItWasMeantToGet(t *testing.T) {
	inherited := []string{"HOME=/Users/me", codexforward.DesktopURLEnv + "=ws://127.0.0.1:1/stale"}
	shared := codexDesktopEnv(inherited, "ws://127.0.0.1:2/fresh")
	if !slices.Contains(shared, codexforward.DesktopURLEnv+"=ws://127.0.0.1:2/fresh") || slices.Contains(shared, inherited[1]) {
		t.Fatalf("shared launch env=%v", shared)
	}
	private := codexDesktopEnv(inherited, "")
	if slices.ContainsFunc(private, func(entry string) bool { return strings.HasPrefix(entry, codexforward.DesktopURLEnv+"=") }) {
		t.Fatalf("a private launch kept a shared URL: %v", private)
	}
}
