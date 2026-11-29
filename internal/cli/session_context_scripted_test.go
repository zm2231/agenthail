package cli

import (
	"strings"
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
		hosted     bool
		scripted   bool
	}{
		{name: "agent SDK script", runtime: surface.RuntimeClaudeCLI, entrypoint: "sdk-ts", scripted: true},
		{name: "claude -p", runtime: surface.RuntimeClaudeCLI, entrypoint: "sdk-cli", scripted: true},
		{name: "started by Agenthail", runtime: surface.RuntimeClaudeCLI, entrypoint: "sdk-ts", origin: true},
		{name: "background agent", runtime: surface.RuntimeClaudeBackground, entrypoint: "sdk-ts"},
		{name: "hosted", runtime: surface.RuntimeClaudeCLI, entrypoint: "sdk-ts", hosted: true},
		{name: "terminal", runtime: surface.RuntimeClaudeCLI, entrypoint: "cli"},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			t.Setenv(claudeEntrypointEnv, c.entrypoint)
			if c.hosted {
				t.Setenv(claudeHostedEnv, "1")
			} else {
				t.Setenv(claudeHostedEnv, "")
			}
			fake := &cliSurface{kind: surface.KindClaude}
			_, store := cliFixture(t, fake)
			if err := store.RecordObservedSession(surface.Session{ID: "run", Surface: surface.KindClaude, RuntimeKind: c.runtime, Cwd: t.TempDir()}); err != nil {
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
			hooks := rootHooks(t, store, fake, 1)

			start := hooks(`{"session_id":"run","hook_event_name":"SessionStart","source":"startup"}`)
			hooks(`{"session_id":"run","hook_event_name":"UserPromptSubmit","prompt":"summarize this file","prompt_id":"p1"}`)
			_, ended, err := store.CurrentTurnEnd("run")
			if err != nil {
				t.Fatal(err)
			}
			if c.scripted {
				if len(start) != 0 || !ended {
					t.Fatalf("a scripted run got %q and opened a turn: %v, want nothing and its last turn still ended", start, !ended)
				}
				return
			}
			if len(start) != 1 || !strings.HasPrefix(start[0], "[Agenthail] You are session run (") || ended {
				t.Fatalf("a conversation got %q and opened a turn: %v, want its card and a new turn", start, !ended)
			}
		})
	}
}
