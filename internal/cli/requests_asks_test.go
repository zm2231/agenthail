package cli

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/zm2231/agenthail/internal/daemon"
	"github.com/zm2231/agenthail/internal/daemonctl"
	"github.com/zm2231/agenthail/internal/extension"
	"github.com/zm2231/agenthail/internal/nodehost"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/claudesurface"
	"github.com/zm2231/agenthail/internal/surface/claudesurface/claudetest"
	"github.com/zm2231/agenthail/internal/testkit"
	"github.com/zm2231/agenthail/internal/testnode"
)

func writeNotesExtension(t *testing.T, home string) {
	t.Helper()
	dir := filepath.Join(extension.Workspace(home), "notes")
	if err := os.MkdirAll(dir, 0o700); err != nil {
		t.Fatal(err)
	}
	manifest := `{"label": "Notes", "capabilities": ["read.all"]}`
	for name, body := range map[string]string{"extension.json": manifest, "server.ts": "export default function () {}\n"} {
		if err := os.WriteFile(filepath.Join(dir, name), []byte(body), 0o600); err != nil {
			t.Fatal(err)
		}
	}
}

func raiseExtensionGrant(t *testing.T, app *App, sessionID, id string) string {
	t.Helper()
	client, err := app.daemonAPI()
	if err != nil {
		t.Fatal(err)
	}
	body, status, callErr := client.call(context.Background(), http.MethodPost, "/api/v1/extensions", nil, map[string]any{"action": "approve", "id": id, "sessionId": sessionID}, nil)
	if status != http.StatusForbidden || !strings.Contains(fmt.Sprint(callErr), "Only the person") {
		t.Fatalf("approve from a session answered %d %s %v", status, body, callErr)
	}
	asks, err := app.registry().SessionAsks(sessionID)
	if err != nil {
		t.Fatal(err)
	}
	asks = slices.DeleteFunc(asks, func(ask registry.Ask) bool {
		return ask.Origin != registry.AskOriginExtensionGrant || ask.State != registry.AskOpen
	})
	if len(asks) != 1 {
		t.Fatalf("the approve raised %+v", asks)
	}
	return asks[0].ID
}

func awaitGranted(t *testing.T, app *App, id string, want []string) {
	t.Helper()
	client, err := app.daemonAPI()
	if err != nil {
		t.Fatal(err)
	}
	testkit.Eventually(t, fmt.Sprintf("%s granted %v", id, want), 15*time.Second, func() bool {
		var view struct {
			Host       string `json:"host"`
			Extensions []struct {
				ID           string   `json:"id"`
				State        string   `json:"state"`
				Capabilities []string `json:"capabilities"`
			} `json:"extensions"`
		}
		if err := client.getJSON(context.Background(), "/api/v1/extensions", nil, &view); err != nil {
			t.Fatal(err)
		}
		for _, ext := range view.Extensions {
			if ext.ID == id {
				return view.Host == "running" && ext.State == "loaded" && slices.Equal(ext.Capabilities, want)
			}
		}
		return false
	})
}

func TestTheCLIAnswersAnExtensionsAskOfASessionThatIsNoLongerRunning(t *testing.T) {
	home, err := os.MkdirTemp("", "ext")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { os.RemoveAll(home) })
	t.Setenv("HOME", home)
	fixture := claudetest.New(t)
	app, r := claudeCLIFixture(t, claudesurface.NewClaude(nil, fixture.Home))
	id := uuid.NewString()
	if err := r.RecordObservedSession(surface.Session{ID: id, Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Status: surface.StatusIdle, Cwd: t.TempDir()}); err != nil {
		t.Fatal(err)
	}
	if err := r.SetAlias("worker", id); err != nil {
		t.Fatal(err)
	}
	writeNotesExtension(t, home)
	serveAppDaemon(t, app, r, app.allSurfaces(), func(d *daemon.Daemon) {
		d.SetExtensionHost(home, func() (nodehost.Launch, error) {
			return nodehost.Launch{Node: testnode.Path(t), Script: filepath.Join(testnode.ExtensionHost(t), "host.mjs"), Version: "test", Env: os.Environ()}, nil
		})
		stop, err := d.StartLocalSocket()
		if err != nil {
			t.Fatal(err)
		}
		t.Cleanup(stop)
	})
	app.localAPIOverride = func() (*daemonAPIClient, error) { return localSocketClient(daemonctl.LocalSocketPath()), nil }

	awaitGranted(t, app, "notes", nil)
	declined := raiseExtensionGrant(t, app, id, "notes")
	listing, err := captureStdout(t, func() error { return app.Run([]string{"requests", "@worker"}) })
	if err != nil || !strings.Contains(listing, "1. Approve") || !strings.Contains(listing, "2. Decline") || strings.Contains(listing, "allow") {
		t.Fatalf("requests = %q, %v", listing, err)
	}
	for _, reply := range []string{"allow", "deny", "always", "sure"} {
		if err := app.Run([]string{"answer", "@worker", reply}); err == nil || !strings.Contains(err.Error(), "Approve") {
			t.Fatalf("answer %s = %v, want the ask's options named", reply, err)
		}
	}
	output, err := captureStdout(t, func() error { return app.Run([]string{"answer", "@worker", "2"}) })
	if err != nil || strings.TrimSpace(output) != declined+" declined for @worker" {
		t.Fatalf("answer 2 = %q, %v", output, err)
	}
	awaitGranted(t, app, "notes", nil)

	approved := raiseExtensionGrant(t, app, id, "notes")
	output, err = captureStdout(t, func() error {
		return app.Run([]string{"answer", "@worker", "approve", "--request", approved, "--json"})
	})
	if err != nil {
		t.Fatal(err)
	}
	var result map[string]string
	if err := json.Unmarshal([]byte(output), &result); err != nil || result["requestId"] != approved || result["outcome"] != "approved" {
		t.Fatalf("answer approve = %q, %v", output, err)
	}
	awaitGranted(t, app, "notes", []string{"read.all"})
	if err := app.Run([]string{"answer", "@worker", "1"}); err == nil || !strings.Contains(err.Error(), "no open requests") {
		t.Fatalf("a second answer = %v, want no open requests", err)
	}
}

func TestTheCLIAnswersASessionsAskByOptionOrInItsOwnWords(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	app, r, host, _, id := hostedClaudeApp(t)
	startTestDaemon(t, app, r, host.Home)
	for turn, reply := range []string{"2", "after the demo"} {
		t.Setenv("AGENTHAIL_SESSION_ID", id)
		if _, err := captureStdout(t, func() error {
			return app.Run([]string{"ask", "Roll back?", "--option", "Roll back", "--option", "Keep it"})
		}); err != nil {
			t.Fatal(err)
		}
		t.Setenv("AGENTHAIL_SESSION_ID", "")
		listing, err := captureStdout(t, func() error { return app.Run([]string{"requests", "@worker"}) })
		if err != nil || !strings.Contains(listing, "2. Keep it") || !strings.Contains(listing, "answer: an option's number, or your own answer") {
			t.Fatalf("requests = %q, %v", listing, err)
		}
		if output, err := captureStdout(t, func() error { return app.Run([]string{"answer", "@worker", reply}) }); err != nil || !strings.Contains(output, "answered") {
			t.Fatalf("answer %q = %q, %v", reply, output, err)
		}
		want := map[int]string{0: "Roll back? Keep it", 1: "Roll back? after the demo"}[turn]
		testkit.Eventually(t, "the answer delivered", 15*time.Second, func() bool {
			turns := host.Turns(t, id)
			return len(turns) == turn+1 && strings.Contains(turns[turn].Text, want)
		})
	}
}

func TestALeadListsAndAnswersFromItsShellTheAskItsWorkerRoutedToIt(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	app, r, host, _, worker := hostedClaudeApp(t)
	lead := uuid.NewString()
	if err := r.RecordObservedSession(surface.Session{ID: lead, Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Status: surface.StatusIdle, Cwd: t.TempDir()}); err != nil {
		t.Fatal(err)
	}
	if err := r.RecordSessionOrigin(registry.OriginOf(worker, lead)); err != nil {
		t.Fatal(err)
	}
	startTestDaemon(t, app, r, host.Home)
	t.Setenv("AGENTHAIL_SESSION_ID", worker)
	if _, err := captureStdout(t, func() error {
		return app.Run([]string{"ask", "Roll back?", "--option", "Roll back", "--option", "Keep it"})
	}); err != nil {
		t.Fatal(err)
	}
	asks, err := r.SessionAsks(worker)
	if err != nil || len(asks) != 1 || asks[0].RoutedTo != lead {
		t.Fatalf("asks = %+v, %v; want one routed to the lead", asks, err)
	}

	t.Setenv("AGENTHAIL_SESSION_ID", lead)
	listing, err := captureStdout(t, func() error { return app.Run([]string{"requests", "@worker"}) })
	if err != nil || !strings.Contains(listing, asks[0].ID) || !strings.Contains(listing, "2. Keep it") {
		t.Fatalf("requests from the lead = %q, %v", listing, err)
	}
	output, err := captureStdout(t, func() error { return app.Run([]string{"answer", "@worker", "2", "--request", asks[0].ID}) })
	if err != nil || !strings.Contains(output, "answered") {
		t.Fatalf("answer from the lead = %q, %v", output, err)
	}
	testkit.Eventually(t, "the answer delivered", 15*time.Second, func() bool {
		turns := host.Turns(t, worker)
		return len(turns) == 1 && strings.Contains(turns[0].Text, "Roll back? Keep it")
	})
	settled, _, err := r.Ask(asks[0].ID)
	if err != nil || settled.State == registry.AskOpen || settled.AnsweredBy != lead {
		t.Fatalf("ask after the answer = %+v, %v; want answered by the lead", settled, err)
	}
}
