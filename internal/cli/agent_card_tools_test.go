package cli

import (
	"encoding/json"
	"os"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
)

func TestASessionWithAgenthailsToolsIsTaughtTheToolsAndATerminalOneTheCLI(t *testing.T) {
	app, _, _ := cardFixture(t)

	terminal := helpAgentAs(t, app, "planner-conversation")
	for _, want := range []string{`agenthail send <@alias|session-id> "<message>"`, "agenthail thread create", "agenthail whoami --json always has the current answer", "agenthail ledger ready", "agenthail ledger start|log|review <item>", `agenthail ledger add "<what's broken>" --found-in <your item>`} {
		if !strings.Contains(terminal, want) {
			t.Fatalf("the terminal card does not say %q:\n%s", want, terminal)
		}
	}
	if strings.Contains(terminal, "agenthail_") {
		t.Fatalf("the terminal card names tools it does not have:\n%s", terminal)
	}

	installRelayInRoot(t)
	own := helpAgentAs(t, app, "planner-conversation")
	if !strings.Contains(own, toolCardLine) || strings.Contains(own, "agenthail_end_turn") {
		t.Fatalf("a terminal session whose own config starts the relay is not taught the tools without ending its turns through one:\n%s", own)
	}

	if _, err := app.Registry.IssueSessionCredential("planner-conversation", time.Now()); err != nil {
		t.Fatal(err)
	}
	hosted := helpAgentAs(t, app, "planner-conversation")
	if !strings.Contains(hosted, `agenthail_end_turn {"headline":"<what changed for the person, under 80 characters>"}`) {
		t.Fatalf("a session on the server Agenthail gave it is not told to end its turns:\n%s", hosted)
	}
	for _, want := range []string{
		`agenthail_send {"target":"<@alias|session-id>","message":"<message>"}`,
		`agenthail_create {"surface":"claude|codex"`,
		`agenthail_wait {"tasks":["<taskId>"]}`,
		`agenthail_channel_send {"channel":"#project-card"`,
		`agenthail_ledger_read {"view":"ready"}`,
		`agenthail_ledger_write {"op":"work","request":{"action":"claim|log|submit","itemId":"<item>"}}`,
		`"fields":{"from":"<your item>"}`,
		"agenthail_whoami always has the current answer",
	} {
		if !strings.Contains(hosted, want) {
			t.Fatalf("the hosted card does not say %q:\n%s", want, hosted)
		}
	}
	if strings.Contains(hosted, "agenthail send") || strings.Contains(hosted, "agenthail thread create") {
		t.Fatalf("the hosted card still teaches the CLI:\n%s", hosted)
	}

	var pinned struct {
		CLICardBytes     int `json:"cliCardBytes"`
		OwnToolCardBytes int `json:"ownToolCardBytes"`
		MCPCardBytes     int `json:"mcpCardBytes"`
	}
	data, err := os.ReadFile("../agenttools/budget.json")
	if err != nil || json.Unmarshal(data, &pinned) != nil {
		t.Fatalf("read budget: %v", err)
	}
	if len(terminal) != pinned.CLICardBytes || len(own) != pinned.OwnToolCardBytes || len(hosted) != pinned.MCPCardBytes {
		t.Fatalf("the cards changed size; if that is intended, set cliCardBytes to %d, ownToolCardBytes to %d and mcpCardBytes to %d in internal/agenttools/budget.json (pinned %d, %d and %d)", len(terminal), len(own), len(hosted), pinned.CLICardBytes, pinned.OwnToolCardBytes, pinned.MCPCardBytes)
	}
}

func TestTheHookLeavesTheCardOfACodexThreadOnItsGivenServerToTheDaemon(t *testing.T) {
	app, starter, cwd := cardFixture(t)
	serveCreates(t, app)
	pending, err := app.Registry.IssuePendingCredential(nil, time.Now(), time.Minute)
	if err != nil {
		t.Fatal(err)
	}
	if claimed, err := app.Registry.ClaimPendingCredential(pending.Ref, "thread-new", time.Now()); err != nil || !claimed {
		t.Fatalf("claimed=%v err=%v", claimed, err)
	}
	var hooked []map[string]any
	starter.ready = true
	starter.during = func() {
		for _, event := range []string{"SessionStart", "UserPromptSubmit"} {
			hook := `{"session_id":"thread-new","hook_event_name":"` + event + `","source":"startup","prompt":"Build it"}`
			hooked = append(hooked, app.sessionContext(strings.NewReader(hook), "codex", 0, time.Now()))
		}
	}
	if _, err := captureStdout(t, func() error {
		return app.Run([]string{"thread", "create", "codex", "Build it", "--cwd", cwd, "--alias", "builder", "--from", "@planner", "--json"})
	}); err != nil {
		t.Fatal(err)
	}
	for _, output := range hooked {
		context, _ := output["hookSpecificOutput"].(map[string]any)
		if text, _ := context["additionalContext"].(string); strings.Contains(text, "You are @builder") {
			t.Fatalf("the hook gave the thread its card, which the daemon gives with its turns:\n%s", text)
		}
	}
	if _, found, err := app.Registry.ContextGiven("thread-new"); err != nil || found {
		t.Fatalf("the hook recorded a card given (found=%v err=%v)", found, err)
	}
}

func TestAThreadThatCannotBeRecordedBeforeItsFirstTurnIsReportedAsNotSent(t *testing.T) {
	app, starter, cwd := cardFixture(t)
	serveCreates(t, app)
	starter.session.RuntimeKind = ""
	starter.ready = true
	turned := false
	starter.during = func() { turned = true }
	output, err := captureStdout(t, func() error {
		return app.Run([]string{"thread", "create", "codex", "Build it", "--cwd", cwd, "--json"})
	})
	if err == nil || !strings.Contains(output+err.Error(), "which was not sent") {
		t.Fatalf("output=%s err=%v", output, err)
	}
	if turned {
		t.Fatal("the first turn ran though the thread was not recorded")
	}
}

func TestAHostedLeadIsToldToReadAndAnswerPromptsWithTheTools(t *testing.T) {
	app, _, _ := cardFixture(t)
	if _, err := app.Registry.IssueSessionCredential("lead-conversation", time.Now()); err != nil {
		t.Fatal(err)
	}
	text := helpAgentAs(t, app, "lead-conversation")
	if !strings.Contains(text, `read the request with agenthail_requests {"sessionId":"<target>"} (answer with agenthail_answer)`) || strings.Contains(text, "agenthail requests") {
		t.Fatalf("the hosted lead is not told to use the tools for prompts:\n%s", text)
	}
}

func TestAConversationTheClaudeHostOpenedWithoutItsAgenthailServerIsTaughtTheCLI(t *testing.T) {
	withoutSessionContextLimit(t)
	card := func(t *testing.T, tools string) string {
		app, _, _ := cardFixture(t)
		if _, err := app.Registry.IssueSessionCredential("planner-conversation", time.Now()); err != nil {
			t.Fatal(err)
		}
		output := app.sessionContext(strings.NewReader(`{"session_id":"planner-conversation","hook_event_name":"SessionStart","source":"resume","agenthail_tools":"`+tools+`"}`), surface.KindClaude, 4242, time.Now())
		hook, _ := output["hookSpecificOutput"].(map[string]any)
		text, _ := hook["additionalContext"].(string)
		return text
	}
	if absent := card(t, "absent"); !strings.Contains(absent, `agenthail send <@alias|session-id> "<message>"`) || strings.Contains(absent, "agenthail_") {
		t.Fatalf("a conversation without its agenthail server is taught tools it does not have:\n%s", absent)
	}
	if attached := card(t, "attached"); !strings.Contains(attached, `agenthail_end_turn {"headline":"<what changed for the person, under 80 characters>"}`) {
		t.Fatalf("a conversation with its agenthail server is not taught its tools:\n%s", attached)
	}
}
