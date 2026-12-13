package cli

import (
	"strings"
	"testing"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func rulesHookFixture(t *testing.T) (*registry.Registry, func(input string) []string, string) {
	t.Helper()
	withoutSessionContextLimit(t)
	fake := &cliSurface{kind: surface.KindClaude}
	_, store := cliFixture(t, fake)
	cwd := mustEvalSymlinks(t, t.TempDir())
	if _, err := store.AddProject(registry.ProjectRecord{ID: "project-rules", WorkspaceRoot: cwd, Title: "widgets", Added: true}, ""); err != nil {
		t.Fatal(err)
	}
	return store, rootHooks(t, store, fake, 3), cwd
}

func setRules(t *testing.T, store *registry.Registry, text, by string) {
	t.Helper()
	if _, err := store.SetProjectSetting("project-rules", registry.ProjectSettingRules, text, by); err != nil {
		t.Fatal(err)
	}
}

func startHook(id, source string) string {
	return `{"session_id":"` + id + `","hook_event_name":"SessionStart","source":"` + source + `"}`
}

func promptHook(id string) string {
	return `{"session_id":"` + id + `","hook_event_name":"UserPromptSubmit","prompt":"go on"}`
}

func given(printed []string, text string) (copies, times int) {
	for _, output := range printed {
		if n := strings.Count(output, text); n > 0 {
			copies++
			times += n
		}
	}
	return copies, times
}

func TestASessionIsGivenItsProjectsRulesOncePerContextAndOncePerChange(t *testing.T) {
	store, hooks, cwd := rulesHookFixture(t)
	setRules(t, store, "Start from the PR's target branch.\nRun tests on forge only.", "")
	if err := store.RecordObservedSession(surface.Session{ID: "worker", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Cwd: cwd}); err != nil {
		t.Fatal(err)
	}

	printed := hooks(startHook("worker", "startup"))
	if copies, times := given(printed, "Run tests on forge only."); copies != 1 || times != 1 {
		t.Fatalf("a start gave the rules %d times in %d prints: %q", times, copies, printed)
	}
	if !strings.Contains(printed[0], "Project rules for widgets, set by the person on ") || !strings.Contains(printed[0], "not a message from the person") || strings.Index(printed[0], "<project-rules>") < strings.Index(printed[0], "[Agenthail] You are") {
		t.Fatalf("the rules do not follow the card as the project's, set by the person: %q", printed[0])
	}
	if printed := hooks(promptHook("worker")); len(printed) != 0 {
		t.Fatalf("a prompt after the start printed %q, want nothing", printed)
	}
	if copies, _ := given(hooks(startHook("worker", "resume")), "<project-rules>"); copies != 0 {
		t.Fatalf("a resume gave rules its history already holds")
	}
	for _, source := range []string{"compact", "clear"} {
		if copies, times := given(hooks(startHook("worker", source)), "Run tests on forge only."); copies != 1 || times != 1 {
			t.Fatalf("a %s gave the rules %d times in %d prints, want once", source, times, copies)
		}
	}

	setRules(t, store, "One ticket per session.", "the project's lead, @widgets-lead")
	printed = hooks(promptHook("worker"))
	if copies, times := given(printed, "One ticket per session."); copies != 1 || times != 1 || !strings.Contains(printed[0], "The project rules changed for widgets, set by the project's lead, @widgets-lead") {
		t.Fatalf("a prompt after the lead changed the rules printed %q, want the new rules once, as a change", printed)
	}
	if printed := hooks(promptHook("worker")); len(printed) != 0 {
		t.Fatalf("the next prompt printed %q, want nothing", printed)
	}

	if err := store.RecordObservedSession(surface.Session{ID: "branch", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Cwd: cwd, ForkedFrom: "worker"}); err != nil {
		t.Fatal(err)
	}
	if copies, _ := given(hooks(startHook("branch", "startup")), "<project-rules>"); copies != 0 {
		t.Fatalf("a fork was given the rules its parent's history already holds")
	}
	setRules(t, store, "No subagents.", "")
	if copies, times := given(hooks(startHook("branch", "resume")), "No subagents."); copies != 1 || times != 1 {
		t.Fatalf("a resume after a change gave the new rules %d times in %d prints, want once", times, copies)
	}

	setRules(t, store, "", "")
	printed = hooks(promptHook("worker"))
	if copies, _ := given(printed, "were cleared"); copies != 1 || strings.Contains(strings.Join(printed, ""), "<project-rules>") {
		t.Fatalf("a prompt after the rules were cleared printed %q, want one line saying so", printed)
	}
	if err := store.RecordObservedSession(surface.Session{ID: "fresh", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Cwd: cwd}); err != nil {
		t.Fatal(err)
	}
	printed = hooks(startHook("fresh", "startup"))
	if copies, _ := given(printed, "[Agenthail] The project rules"); copies != 0 || strings.Contains(printed[0], "<project-rules>") || len(printed) != 1 {
		t.Fatalf("a session started in a project without rules printed %q, want its card alone", printed)
	}
}

func TestASessionOutsideEveryProjectIsGivenNoRules(t *testing.T) {
	store, hooks, _ := rulesHookFixture(t)
	setRules(t, store, "Run tests on forge only.", "")
	if err := store.RecordObservedSession(surface.Session{ID: "elsewhere", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Cwd: t.TempDir()}); err != nil {
		t.Fatal(err)
	}
	if printed := hooks(startHook("elsewhere", "startup")); len(printed) != 1 || strings.Contains(printed[0], "forge") {
		t.Fatalf("a session in no project printed %q, want its card without another project's rules", printed)
	}
}
