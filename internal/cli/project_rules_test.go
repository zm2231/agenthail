package cli

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestProjectRulesSetsShowsAndClearsAProjectsRules(t *testing.T) {
	app, _, _, api := federatedCLIFixture(t, true)
	api.snapshot = strings.Replace(projectsSnapshot, `"sessionCount":3,`, `"sessionCount":3,"rules":{"text":"Run tests on forge only.","changedBy":"the project's lead, @widget-lead","changedAt":"2026-12-09T15:00:00Z","host":"vps"},`, 1)
	output, err := captureStdout(t, func() error { return app.Run([]string{"project", "rules", "/work/widget"}) })
	if err != nil || !strings.Contains(output, "widget rules, set by the project's lead, @widget-lead on vps") || !strings.Contains(output, "Run tests on forge only.") {
		t.Fatalf("show printed %q err=%v", output, err)
	}

	file := filepath.Join(t.TempDir(), "rules.md")
	if err := os.WriteFile(file, []byte("\n  No subagents.\n\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	api.response = `{"ok":true,"setting":{"project":"repo:github.com/example/widget","name":"rules","value":"No subagents."}}`
	output, err = captureStdout(t, func() error { return app.Run([]string{"project", "rules", "/work/widget", "--file", file}) })
	if err != nil || !strings.Contains(output, "widget: rules set on every paired host") {
		t.Fatalf("set printed %q err=%v", output, err)
	}
	api.response = `{"ok":true,"setting":{"project":"repo:github.com/example/widget","name":"rules","value":""}}`
	if output, err = captureStdout(t, func() error { return app.Run([]string{"project", "rules", "/work/widget", "--clear"}) }); err != nil || !strings.Contains(output, "widget: rules cleared") {
		t.Fatalf("clear printed %q err=%v", output, err)
	}
	actions, _ := api.recorded()
	if len(actions) != 2 || actions[0]["action"] != "project-setting" || actions[0]["projectId"] != "repo:github.com/example/widget" || actions[0]["setting"] != "rules" || actions[0]["value"] != "No subagents." || actions[1]["value"] != "" {
		t.Fatalf("actions=%v", actions)
	}

	if err := os.WriteFile(file, []byte(strings.Repeat("x", 4097)), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := app.Run([]string{"project", "rules", "/work/widget", "--file", file}); err == nil || !strings.Contains(err.Error(), "at most 4096") {
		t.Fatalf("rules over the limit: err=%v", err)
	}
	if err := app.Run([]string{"project", "rules", "/work/widget", "--file", file, "--clear"}); err == nil || !strings.Contains(err.Error(), "project rules") {
		t.Fatalf("--file with --clear: err=%v", err)
	}
	if err := os.WriteFile(file, []byte("Run tests \xff on forge."), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := app.Run([]string{"project", "rules", "/work/widget", "--file", file}); err == nil || !strings.Contains(err.Error(), "not UTF-8") {
		t.Fatalf("a file that is not UTF-8: err=%v", err)
	}
	stdin, err := os.Open(file)
	if err != nil {
		t.Fatal(err)
	}
	defer stdin.Close()
	previous := os.Stdin
	os.Stdin = stdin
	t.Cleanup(func() { os.Stdin = previous })
	if err := app.Run([]string{"project", "rules", "/work/widget", "--file", "-"}); err == nil || !strings.Contains(err.Error(), "not UTF-8") {
		t.Fatalf("stdin that is not UTF-8: err=%v", err)
	}
	if actions, _ := api.recorded(); len(actions) != 2 {
		t.Fatalf("a refused command reached the daemon: %v", actions)
	}
}
