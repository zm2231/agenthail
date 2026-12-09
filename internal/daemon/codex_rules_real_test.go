package daemon

import (
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/testkit"
)

func TestACodexThreadIsGivenItsProjectsRulesOncePerChangeAndAfterACompaction(t *testing.T) {
	model := &replyingModel{}
	d, real, cwd, action := codexContextDaemon(t, model)
	if _, err := d.Registry.AddProject(registry.ProjectRecord{ID: "project-notes", WorkspaceRoot: cwd, Title: "notes", Added: true}, ""); err != nil {
		t.Fatal(err)
	}
	setRules := func(text string) {
		t.Helper()
		if _, err := d.Registry.SetProjectSetting("project-notes", registry.ProjectSettingRules, text, ""); err != nil {
			t.Fatal(err)
		}
	}
	requestWith := func(message string) string {
		t.Helper()
		var found string
		testkit.Eventually(t, "the model request with "+message, 60*time.Second, func() bool {
			for index := model.count() - 1; index >= 0; index-- {
				if request := model.request(index); strings.Contains(request, message) {
					found = request
					return true
				}
			}
			return false
		})
		return found
	}
	setRules("Run tests on forge only.")
	created := action(map[string]any{"action": "session-create", "surface": "codex", "message": "Start the notes app.", "cwd": cwd, "alias": "notes", "model": deferringModel})
	id, _ := created["session"].(map[string]any)["id"].(string)
	app := dialAppServer(t, real.Socket())
	awaitCodexTurns(t, app, id, 1)
	if first := requestWith("Start the notes app."); strings.Count(first, "Run tests on forge only.") != 1 || !strings.Contains(first, "Project rules for notes, set by the person") {
		t.Fatalf("the first turn is given the project's rules %d times, want once, as the project's", strings.Count(first, "Run tests on forge only."))
	}

	action(map[string]any{"action": "send", "sessionId": id, "message": "Carry on."})
	awaitCodexTurns(t, app, id, 2)
	if again := requestWith("Carry on."); strings.Count(again, "Run tests on forge only.") != 1 {
		t.Fatalf("a later turn holds the rules %d times, want the once it was given", strings.Count(again, "Run tests on forge only."))
	}

	setRules("One ticket per session.")
	action(map[string]any{"action": "send", "sessionId": id, "message": "Next ticket."})
	awaitCodexTurns(t, app, id, 3)
	if changed := requestWith("Next ticket."); strings.Count(changed, "One ticket per session.") != 1 {
		t.Fatalf("the turn after a change holds the new rules %d times, want once", strings.Count(changed, "One ticket per session."))
	}

	app.call(t, "thread/compact/start", map[string]any{"threadId": id})
	awaitCodexTurns(t, app, id, 4)
	action(map[string]any{"action": "send", "sessionId": id, "message": "After the compaction."})
	awaitCodexTurns(t, app, id, 5)
	if after := requestWith("After the compaction."); strings.Count(after, "One ticket per session.") != 1 {
		t.Fatalf("after a compaction the thread holds the rules %d times, want once", strings.Count(after, "One ticket per session."))
	}

	setRules("")
	action(map[string]any{"action": "send", "sessionId": id, "message": "Rules gone."})
	awaitCodexTurns(t, app, id, 6)
	if cleared := requestWith("Rules gone."); !strings.Contains(cleared, "The project rules for notes were cleared") {
		t.Fatalf("the turn after the rules were cleared is not told so")
	}
}
