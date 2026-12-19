package cli

import (
	"net/http"
	"net/http/httptest"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func TestAScriptedClaudeRunGetsNoContextAndNoTurnWhileConversationsKeepTheirs(t *testing.T) {
	withoutSessionContextLimit(t)
	cases := []struct {
		name       string
		runtime    surface.RuntimeKind
		entrypoint string
		origin     bool
		hosted     string
		scripted   bool
	}{
		{name: "agent SDK script", runtime: surface.RuntimeClaudeCLI, entrypoint: "sdk-ts", scripted: true},
		{name: "claude -p", runtime: surface.RuntimeClaudeCLI, entrypoint: "sdk-cli", scripted: true},
		{name: "started by Agenthail", runtime: surface.RuntimeClaudeCLI, entrypoint: "sdk-ts", origin: true},
		{name: "background agent", runtime: surface.RuntimeClaudeBackground, entrypoint: "sdk-ts"},
		{name: "hosted", runtime: surface.RuntimeClaudeCLI, entrypoint: "sdk-ts", hosted: "run"},
		{name: "claude -p from a hosted session's tool", runtime: surface.RuntimeClaudeCLI, entrypoint: "sdk-ts", hosted: "hosted-parent", scripted: true},
		{name: "terminal", runtime: surface.RuntimeClaudeCLI, entrypoint: "cli"},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			t.Setenv(claudeEntrypointEnv, c.entrypoint)
			t.Setenv(claudeHostedEnv, c.hosted)
			app, store := cliFixture(t, &cliSurface{kind: surface.KindClaude})
			var mu sync.Mutex
			var requests []string
			daemon := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				mu.Lock()
				requests = append(requests, r.URL.Path)
				mu.Unlock()
				w.Write([]byte(`{}`))
			}))
			t.Cleanup(daemon.Close)
			app.daemonAPIOverride = func() (*daemonAPIClient, error) {
				return &daemonAPIClient{baseURL: daemon.URL, httpClient: daemon.Client()}, nil
			}
			cwd := t.TempDir()
			if err := store.RecordObservedSession(surface.Session{ID: "run", Surface: surface.KindClaude, RuntimeKind: c.runtime, Cwd: cwd}); err != nil {
				t.Fatal(err)
			}
			if _, err := store.SetCoordinator(registry.CoordinatorSpec{ProjectID: "repo:github.com/example/widget", ProjectRoot: cwd, Name: "widget-lead", Surface: "claude", Cwd: cwd}, registry.CoordinatorChange{SessionID: "run", ChangedBy: "fixture"}); err != nil {
				t.Fatal(err)
			}
			if c.origin {
				if err := store.RecordSessionOrigin(registry.OriginOf("run", "")); err != nil {
					t.Fatal(err)
				}
			}
			if _, err := store.EndTurn(registry.TurnEnd{SessionID: "run"}, "", time.Now().Add(-time.Minute)); err != nil {
				t.Fatal(err)
			}
			hook := func(input string) string {
				output := app.sessionContext(strings.NewReader(input), surface.KindClaude, 4242, time.Now())
				if output == nil {
					return ""
				}
				return output["hookSpecificOutput"].(map[string]any)["additionalContext"].(string)
			}

			start := hook(`{"session_id":"run","hook_event_name":"SessionStart","source":"startup"}`)
			prompt := hook(`{"session_id":"run","hook_event_name":"UserPromptSubmit","prompt":"summarize this file","prompt_id":"p1"}`)
			_, ended, err := store.CurrentTurnEnd("run")
			if err != nil {
				t.Fatal(err)
			}
			mu.Lock()
			captured := slices.Contains(requests, "/api/v1/ledger/capture")
			backlog := slices.Contains(requests, "/api/v1/ledger/backlog-line")
			sent := len(requests)
			mu.Unlock()
			if c.scripted {
				if start != "" || prompt != "" || !ended || sent != 0 {
					t.Fatalf("a scripted run got %q and %q, opened a turn: %v, sent the daemon %d requests; want nothing", start, prompt, !ended, sent)
				}
				return
			}
			if !strings.HasPrefix(start, "[Agenthail] You are @widget-lead (") || ended || !captured || !backlog {
				t.Fatalf("a coordinating conversation got %q, opened a turn: %v, captured its prompt: %v, asked for its backlog: %v; want all four", start, !ended, captured, backlog)
			}
		})
	}
}
