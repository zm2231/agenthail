package cli

import (
	"net/http"
	"strings"
	"testing"
)

const projectsSnapshot = `{"projects":[
{"id":"repo:github.com/example/widget","displayName":"widget","kind":"git","key":"repo:github.com/example/widget","sessionCount":3,"checkouts":[
 {"host":{"id":"local","name":"laptop","state":"local"},"projectId":"p-widget-laptop","rootPath":"/work/widget","added":true,"sessionCount":2},
 {"host":{"id":"h0123456789ab","name":"vps","state":"connected"},"projectId":"h0123456789ab::implicit:/home/remote/widget","rootPath":"/home/remote/widget","sessionCount":1}]},
{"id":"h0123456789ab::implicit:/home/remote/scratch/widget","displayName":"widget","kind":"git","sessionCount":1,"checkouts":[
 {"host":{"id":"h0123456789ab","name":"vps","state":"connected"},"projectId":"h0123456789ab::implicit:/home/remote/scratch/widget","rootPath":"/home/remote/scratch/widget","sessionCount":1}]},
{"id":"p-notes","displayName":"notes","kind":"folder","archived":true,"checkouts":[
 {"host":{"id":"local","name":"laptop","state":"local"},"projectId":"p-notes","rootPath":"/work/notes","added":true,"archived":true}]}]}`

func TestProjectListHidesArchivedUnlessAll(t *testing.T) {
	app, _, _, api := federatedCLIFixture(t, true)
	api.snapshot = projectsSnapshot
	output, err := captureStdout(t, func() error { return app.Run([]string{"project", "list"}) })
	if err != nil || !strings.Contains(output, "laptop,vps") || !strings.Contains(output, " /work/widget\n") || !strings.Contains(output, " /home/remote/scratch/widget\n") || strings.Contains(output, "notes") {
		t.Fatalf("output=%q err=%v", output, err)
	}
	output, err = captureStdout(t, func() error { return app.Run([]string{"project", "list", "--all"}) })
	if err != nil || !strings.Contains(output, "notes (archived)") {
		t.Fatalf("output=%q err=%v", output, err)
	}
}

func TestProjectArchiveResolvesByIdAndRejectsAmbiguousNames(t *testing.T) {
	app, _, _, api := federatedCLIFixture(t, true)
	api.snapshot = projectsSnapshot
	api.response = `{"ok":true}`
	if err := app.Run([]string{"project", "archive", "widget"}); err == nil || !strings.Contains(err.Error(), "ambiguous") {
		t.Fatalf("err=%v", err)
	}
	if err := app.Run([]string{"project", "archive", "repo:github.com/example/widget-before"}); err == nil || err.Error() != `no project matched "repo:github.com/example/widget-before"; a project's id can change, for example after its repository's origin changed; see 'agenthail project list --all' for the current ones` {
		t.Fatalf("err=%v", err)
	}
	if _, err := captureStdout(t, func() error {
		return app.Run([]string{"project", "archive", "h0123456789ab::implicit:/home/remote/scratch/widget"})
	}); err != nil {
		t.Fatal(err)
	}
	if _, err := captureStdout(t, func() error { return app.Run([]string{"project", "unarchive", "NOTES"}) }); err != nil {
		t.Fatal(err)
	}
	actions, _ := api.recorded()
	if len(actions) != 2 || actions[0]["action"] != "project-archive" || actions[0]["projectId"] != "h0123456789ab::implicit:/home/remote/scratch/widget" || actions[1]["action"] != "project-unarchive" || actions[1]["projectId"] != "p-notes" {
		t.Fatalf("actions=%v", actions)
	}
}

func TestProjectAddSendsAnAbsolutePathAndTitle(t *testing.T) {
	app, _, _, api := federatedCLIFixture(t, true)
	folder := t.TempDir()
	api.response = `{"ok":true,"project":{"id":"p-x","localId":"p-x","displayName":"Web app","rootPath":"` + folder + `","kind":"folder","added":true},"created":true}`
	output, err := captureStdout(t, func() error { return app.Run([]string{"project", "add", folder, "--name", "Web app"}) })
	if err != nil || !strings.Contains(output, "added project Web app") {
		t.Fatalf("output=%q err=%v", output, err)
	}
	actions, _ := api.recorded()
	if len(actions) != 1 || actions[0]["action"] != "project-add" || actions[0]["path"] != folder || actions[0]["title"] != "Web app" {
		t.Fatalf("actions=%v", actions)
	}
}

func TestProjectRemoveSendsTheAddedCheckout(t *testing.T) {
	app, _, _, api := federatedCLIFixture(t, true)
	api.snapshot = projectsSnapshot
	api.response = `{"ok":true}`
	if _, err := captureStdout(t, func() error { return app.Run([]string{"project", "remove", "/work/widget"}) }); err != nil {
		t.Fatal(err)
	}
	if err := app.Run([]string{"project", "remove", "h0123456789ab::implicit:/home/remote/scratch/widget"}); err == nil || !strings.Contains(err.Error(), "was not added") {
		t.Fatalf("err=%v", err)
	}
	actions, _ := api.recorded()
	if len(actions) != 1 || actions[0]["action"] != "project-remove" || actions[0]["projectId"] != "p-widget-laptop" {
		t.Fatalf("actions=%v", actions)
	}
}

func TestThreadArchiveRoutesARemoteSessionThroughTheDaemon(t *testing.T) {
	app, _, _, api := federatedCLIFixture(t, true)
	api.response = `{"ok":true}`
	if _, err := captureStdout(t, func() error { return app.Run([]string{"thread", "archive", "vps::@builder"}) }); err != nil {
		t.Fatal(err)
	}
	actions, _ := api.recorded()
	if len(actions) != 1 || actions[0]["action"] != "session-archive" || actions[0]["sessionId"] != vpsBuilder.ID {
		t.Fatalf("actions=%v", actions)
	}
}

func TestProjectListNamesEachProjectsLeadAsThisHostAddressesIt(t *testing.T) {
	app, _, _, api := federatedCLIFixture(t, true)
	laptop := `{"id":"local","name":"laptop","state":"local"}`
	vps := `{"id":"h0123456789ab","name":"vps","state":"connected"}`
	api.snapshot = `{"projects":[
{"id":"repo:github.com/example/widget","displayName":"widget","kind":"git","checkouts":[{"host":` + laptop + `,"projectId":"p-widget","rootPath":"/work/widget"}],"coordinators":[{"host":` + laptop + `,"name":"widget-lead","surface":"claude"}]},
{"id":"repo:github.com/example/api","displayName":"api","kind":"git","checkouts":[{"host":` + vps + `,"projectId":"h0123456789ab::implicit:/srv/api","rootPath":"/srv/api"}],"coordinators":[{"host":` + vps + `,"name":"api-lead","surface":"codex"}]},
{"id":"repo:github.com/example/site","displayName":"site","kind":"git","checkouts":[{"host":` + laptop + `,"projectId":"p-site","rootPath":"/work/site"}],"coordinators":[{"host":` + laptop + `,"name":"site-lead","surface":"claude"},{"host":` + vps + `,"name":"site-vps","surface":"codex"}]},
{"id":"p-notes","displayName":"notes","kind":"folder","checkouts":[{"host":` + laptop + `,"projectId":"p-notes","rootPath":"/work/notes"}],"coordinators":[]}]}`
	output, err := captureStdout(t, func() error { return app.Run([]string{"project", "list"}) })
	if err != nil {
		t.Fatal(err)
	}
	lines := map[string]string{}
	for _, line := range strings.Split(output, "\n") {
		if fields := strings.Fields(line); len(fields) > 2 {
			lines[fields[0]] = fields[2]
		}
	}
	if lines["PROJECT"] != "LEAD" || lines["widget"] != "@widget-lead" || lines["api"] != "vps::@api-lead" || lines["notes"] != "-" || !strings.Contains(output, "conflict (2)") {
		t.Fatalf("output=%q", output)
	}
}

func TestProjectRenameNamesTheProjectOnEveryHost(t *testing.T) {
	app, _, _, api := federatedCLIFixture(t, true)
	api.snapshot = projectsSnapshot
	api.response = `{"ok":true}`
	output, err := captureStdout(t, func() error { return app.Run([]string{"project", "rename", "/work/widget", "Widget app"}) })
	if err != nil || !strings.Contains(output, "renamed project widget to Widget app") {
		t.Fatalf("output=%q err=%v", output, err)
	}
	actions, _ := api.recorded()
	if len(actions) != 1 || actions[0]["action"] != "project-rename" || actions[0]["projectId"] != "repo:github.com/example/widget" || actions[0]["title"] != "Widget app" {
		t.Fatalf("actions=%v", actions)
	}
	if err := app.Run([]string{"project", "rename", "widget"}); err == nil || !strings.Contains(err.Error(), "project rename") {
		t.Fatalf("err=%v", err)
	}
}

func TestProjectMCPSetsTheProjectsToolsAndSaysWhereItHolds(t *testing.T) {
	app, _, _, api := federatedCLIFixture(t, true)
	api.snapshot = projectsSnapshot
	api.response = `{"ok":true,"setting":{"project":"repo:github.com/example/widget","name":"mcp","value":"off"}}`
	output, err := captureStdout(t, func() error { return app.Run([]string{"project", "mcp", "/work/widget", "off"}) })
	if err != nil || !strings.Contains(output, "widget: Claude sessions started outside Agenthail get no Agenthail tools, on every paired host") {
		t.Fatalf("output=%q err=%v", output, err)
	}
	actions, _ := api.recorded()
	if len(actions) != 1 || actions[0]["action"] != "project-setting" || actions[0]["projectId"] != "repo:github.com/example/widget" || actions[0]["setting"] != "mcp" || actions[0]["value"] != "off" {
		t.Fatalf("actions=%v", actions)
	}
	if err := app.Run([]string{"project", "mcp", "/work/widget", "maybe"}); err == nil || !strings.Contains(err.Error(), "project mcp") {
		t.Fatalf("err=%v", err)
	}
}

func TestProjectWorktreeBaseSetsAndClearsAndTheListShowsIt(t *testing.T) {
	app, _, _, api := federatedCLIFixture(t, true)
	api.snapshot = projectsSnapshot
	api.response = `{"ok":true,"setting":{"project":"repo:github.com/example/widget","name":"worktree-base","value":"origin/main"}}`
	output, err := captureStdout(t, func() error {
		return app.Run([]string{"project", "worktree-base", "/work/widget", "origin/main"})
	})
	if err != nil || !strings.Contains(output, "widget: worktree sessions start from origin/main, on every paired host") {
		t.Fatalf("output=%q err=%v", output, err)
	}
	if err := app.Run([]string{"project", "worktree-prefix", "/work/widget", "--clear"}); err != nil {
		t.Fatal(err)
	}
	actions, _ := api.recorded()
	if len(actions) != 2 || actions[0]["setting"] != "worktree-base" || actions[0]["value"] != "origin/main" || actions[1]["action"] != "project-setting" || actions[1]["setting"] != "worktree-prefix" || actions[1]["value"] != "" {
		t.Fatalf("actions=%v", actions)
	}
	if err := app.Run([]string{"project", "worktree-base", "/work/widget"}); err == nil || !strings.Contains(err.Error(), "project worktree-base") {
		t.Fatalf("err=%v", err)
	}
	api.snapshot = strings.Replace(projectsSnapshot, `"displayName":"widget",`, `"displayName":"widget","worktreeBase":"origin/main","worktreePrefix":"zm/",`, 1)
	output, err = captureStdout(t, func() error { return app.Run([]string{"project", "list"}) })
	if err != nil || !strings.Contains(output, "worktree sessions start from origin/main") || !strings.Contains(output, "worktree branches start with zm/") {
		t.Fatalf("output=%q err=%v", output, err)
	}
	output, err = captureStdout(t, func() error { return app.Run([]string{"project", "list", "--json"}) })
	if err != nil || !strings.Contains(output, `"worktreeBase":"origin/main"`) || !strings.Contains(output, `"worktreePrefix":"zm/"`) {
		t.Fatalf("json output=%q err=%v", output, err)
	}
}

func TestProjectLinkNamesAJoinedProjectByItsOwnName(t *testing.T) {
	app, _, _, api := federatedCLIFixture(t, true)
	laptop := `{"id":"local","name":"laptop","state":"local"}`
	api.snapshot = `{"projects":[
{"id":"repo:github.com/example/upstream","displayName":"upstream","kind":"git","checkouts":[{"host":` + laptop + `,"projectId":"implicit:/work/fork","rootPath":"/work/fork","linkedFrom":{"id":"repo:github.com/example/fork","displayName":"fork"}}],"coordinators":[],"linked":[{"id":"repo:github.com/example/fork","displayName":"fork"}]},
{"id":"p-notes","displayName":"notes","kind":"git","checkouts":[{"host":` + laptop + `,"projectId":"p-notes","rootPath":"/work/notes"}],"coordinators":[],"sameHistory":[{"id":"repo:github.com/example/upstream","displayName":"upstream"}]}]}`
	api.response = `{"ok":true,"changed":true,"link":{"joined":"p-notes","survivor":"repo:github.com/example/upstream","linked":true}}`
	output, err := captureStdout(t, func() error { return app.Run([]string{"project", "list"}) })
	if err != nil || !strings.Contains(output, "includes fork") || !strings.Contains(output, "same history as upstream; to make them one project: agenthail project link /work/notes repo:github.com/example/upstream") {
		t.Fatalf("output=%q err=%v", output, err)
	}
	if _, err := captureStdout(t, func() error { return app.Run([]string{"project", "unlink", "fork"}) }); err != nil {
		t.Fatal(err)
	}
	if _, err := captureStdout(t, func() error { return app.Run([]string{"project", "link", "notes", "upstream"}) }); err != nil {
		t.Fatal(err)
	}
	actions, _ := api.recorded()
	if len(actions) != 2 || actions[0]["action"] != "project-unlink" || actions[0]["projectId"] != "repo:github.com/example/fork" || actions[1]["action"] != "project-link" || actions[1]["projectId"] != "p-notes" || actions[1]["survivor"] != "repo:github.com/example/upstream" {
		t.Fatalf("actions=%v", actions)
	}
}

func TestProjectRefusalsCarryTheFlagThatResolvesThem(t *testing.T) {
	app, _, _, api := federatedCLIFixture(t, true)
	api.responses = map[string]string{"coordinator-set": `{"error":{"code":"coordinator_exists","message":"the project already has coordinator @widget-lead; replace it to take over"}}`}
	api.statuses = map[string]int{"coordinator-set": http.StatusConflict}
	err := app.Run([]string{"coordinator", "set", "vps::@builder"})
	if err == nil || err.Error() != "the project already has coordinator @widget-lead; replace it to take over (rerun with --replace)" {
		t.Fatalf("err=%v", err)
	}
}
