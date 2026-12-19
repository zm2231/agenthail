package cli

import (
	"context"
	"encoding/json"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/codextest"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/registry/registrytest"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/codexsurface"
	"github.com/zm2231/agenthail/internal/testkit"
)

type listedPrompt struct {
	TurnID string `json:"turnId"`
	Text   string `json:"text"`
	Sender string `json:"sender"`
}

func TestASendFromAPlainTerminalIsThePersonsPromptAndAnAgentsStaysItsOwn(t *testing.T) {
	real := codextest.StartReal(t, &codextest.MockModel{})
	codex := codexsurface.NewCodexIn(codexsurface.CodexHome{Codex: real.CodexHome, State: filepath.Join(real.Home, ".agenthail")}, "")
	r, err := registry.Open(registrytest.Path(t))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { r.Close() })
	t.Setenv("HOME", t.TempDir())
	app := &App{Registry: r, Surfaces: []SurfaceEntry{{Name: string(surface.KindCodex), Surface: codex}}, DefaultTimeout: time.Minute}
	serveAppDaemon(t, app, r, []surface.Surface{codex})
	client, err := app.daemonAPI()
	if err != nil {
		t.Fatal(err)
	}
	cwd := filepath.Join(real.Home, "work")
	if err := os.MkdirAll(cwd, 0o700); err != nil {
		t.Fatal(err)
	}

	worker := createCodexThread(t, app, codex, cwd, "worker", "first ask")
	agent := createCodexThread(t, app, codex, cwd, "agent", "stand by")

	if _, err := captureStdout(t, func() error { return app.Run([]string{"send", "@worker", "second ask"}) }); err != nil {
		t.Fatalf("send from a plain terminal: %v", err)
	}
	idleCodexThread(t, codex, worker, "the plain terminal's turn to end")
	testkit.Eventually(t, "the plain terminal's send journaled as the person's", 30*time.Second, func() bool {
		return userMessageOrigin(t, r, worker, "second ask") == surface.OriginPerson
	})
	prompts := sessionPrompts(t, client, worker)
	sent, first := prompts[0], prompts[1]
	if sent.Text != "second ask" || sent.Sender != "" || sent.TurnID == "" || first.Text != "first ask" {
		t.Fatalf("prompts = %+v", prompts)
	}
	data, status, err := client.action(context.Background(), map[string]any{"action": "session-fork", "sessionId": worker, "fork": surface.ForkOptions{BeforeTurnID: sent.TurnID}})
	if err != nil || status != http.StatusOK {
		t.Fatalf("fork from the plain terminal's prompt: %d %s %v", status, data, err)
	}

	t.Setenv("CODEX_THREAD_ID", agent)
	if _, err := captureStdout(t, func() error { return app.Run([]string{"send", "@worker", "from the agent"}) }); err != nil {
		t.Fatalf("send from inside an agent session: %v", err)
	}
	idleCodexThread(t, codex, worker, "the agent's turn to end")
	testkit.Eventually(t, "the agent's message journaled as a peer's", 30*time.Second, func() bool {
		return userMessageOrigin(t, r, worker, "from the agent") == surface.AgentKindPeer
	})
	for _, prompt := range sessionPrompts(t, client, worker) {
		if strings.Contains(prompt.Text, "from the agent") {
			t.Fatalf("an agent's message was listed as the person's prompt: %+v", prompt)
		}
	}
}

func createCodexThread(t *testing.T, app *App, codex *codexsurface.Codex, cwd, alias, message string) string {
	t.Helper()
	output, err := captureStdout(t, func() error {
		return app.Run([]string{"thread", "create", "codex", message, "--cwd", cwd, "--alias", alias, "--json"})
	})
	var created threadCreateOutput
	if err != nil || json.Unmarshal([]byte(output), &created) != nil || created.Session == nil {
		t.Fatalf("create %s: output=%s err=%v", alias, output, err)
	}
	idleCodexThread(t, codex, created.Session.ID, alias+"'s first turn to end")
	return created.Session.ID
}

func idleCodexThread(t *testing.T, codex *codexsurface.Codex, id, what string) {
	t.Helper()
	testkit.Eventually(t, what, time.Minute, func() bool {
		session, err := codex.Resolve(context.Background(), id)
		return err == nil && session.Status == surface.StatusIdle
	})
}

func sessionPrompts(t *testing.T, client *daemonAPIClient, sessionID string) []listedPrompt {
	t.Helper()
	var page struct {
		Prompts []listedPrompt `json:"prompts"`
	}
	if err := client.getJSON(context.Background(), "/api/v1/prompts", url.Values{"sessionId": {sessionID}}, &page); err != nil {
		t.Fatal(err)
	}
	return page.Prompts
}

func userMessageOrigin(t *testing.T, r *registry.Registry, sessionID, text string) string {
	t.Helper()
	window, err := r.SessionJournalAfter(sessionID, 0, 1000)
	if err != nil {
		t.Fatal(err)
	}
	for _, entry := range window.Entries {
		var payload struct {
			Role   string `json:"role"`
			Origin string `json:"origin"`
			Body   string `json:"body"`
		}
		if json.Unmarshal(entry.Payload, &payload) == nil && payload.Role == "user" && strings.Contains(payload.Body, text) {
			return payload.Origin
		}
	}
	return ""
}
