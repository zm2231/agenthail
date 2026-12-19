package daemon

import (
	"context"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/testkit"
)

func refreshRemotes(t *testing.T, d *Daemon, r *registry.Registry) {
	t.Helper()
	records, err := r.ListProjects()
	if err != nil {
		t.Fatal(err)
	}
	d.refreshProjectRepositories(context.Background(), records, time.Now())
}

func listedProject(t *testing.T, d *Daemon, id string) *dashboardProject {
	t.Helper()
	state, err := d.dashboardState(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	for index := range state.Projects {
		if state.Projects[index].ID == id {
			return &state.Projects[index]
		}
	}
	return nil
}

func leadNames(project *dashboardProject) string {
	if project == nil {
		return "<no project>"
	}
	names := []string{}
	for _, lead := range project.Coordinators {
		names = append(names, lead.Name)
	}
	return strings.Join(names, ",")
}

func TestAnAddedProjectKeepsItsLeadAndSettingsWhenItsFolderGainsChangesAndLosesARemote(t *testing.T) {
	d, r, _, repo := projectsFixture(t)
	id := addedWithLead(t, d, repo)
	if _, err := r.SetProjectSetting(id, registry.ProjectSettingMCP, registry.ProjectMCPOff, ""); err != nil {
		t.Fatal(err)
	}
	if got := leadNames(listedProject(t, d, id)); got != "captain" {
		t.Fatalf("before any remote the project's leads are %q, want captain", got)
	}

	steps := []struct {
		name string
		git  []string
		want string
	}{
		{"gains a remote", []string{"remote", "add", "origin", "https://github.com/example/widget.git"}, "repo:github.com/example/widget"},
		{"changes its remote", []string{"remote", "set-url", "origin", "https://github.com/example/gadget.git"}, "repo:github.com/example/gadget"},
		{"loses its remote", []string{"remote", "remove", "origin"}, "repo:github.com/example/gadget"},
	}
	for _, step := range steps {
		testkit.Git(t, repo, step.git...)
		refreshRemotes(t, d, r)
		project := listedProject(t, d, step.want)
		if got := leadNames(project); got != "captain" {
			t.Fatalf("after the folder %s, project %s has leads %q, want captain", step.name, step.want, got)
		}
		if project.MCP != registry.ProjectMCPOff {
			t.Fatalf("after the folder %s, the project's terminal sessions setting is %q, want off", step.name, project.MCP)
		}
		if stale := listedProject(t, d, id); stale != nil {
			t.Fatalf("after the folder %s, the snapshot still lists the project's own id with leads %q", step.name, leadNames(stale))
		}
	}
}

func TestAFolderWhoseRepositoryHasItsOwnLeadKeepsItsProjectAndSaysWhy(t *testing.T) {
	d, r, _, repo := projectsFixture(t)
	testkit.Git(t, repo, "remote", "add", "origin", "https://github.com/example/widget.git")
	d.discoverCatalog(context.Background())
	key := "repo:github.com/example/widget"
	if _, err := r.SetCoordinator(registry.CoordinatorSpec{ProjectID: key, ProjectRoot: repo, Name: "widget-lead", Surface: "claude", Cwd: repo}, registry.CoordinatorChange{}); err != nil {
		t.Fatal(err)
	}
	clone := testkit.GitRepo(t)
	id := addFolderProject(t, d, clone)
	if _, err := r.SetCoordinator(registry.CoordinatorSpec{ProjectID: id, ProjectRoot: clone, Name: "clone-lead", Surface: "claude", Cwd: clone}, registry.CoordinatorChange{}); err != nil {
		t.Fatal(err)
	}

	testkit.Git(t, clone, "remote", "add", "origin", "https://github.com/example/widget.git")
	refreshRemotes(t, d, r)
	kept := listedProject(t, d, id)
	if got := leadNames(kept); got != "clone-lead" {
		t.Fatalf("the clone's project has leads %q, want its own clone-lead", got)
	}
	if kept.MoveRefused == nil || kept.MoveRefused.To != key || !strings.Contains(kept.MoveRefused.Reason, "github.com/example/widget already has its own lead") {
		t.Fatalf("the clone's project says %+v, want why it kept its own identity", kept.MoveRefused)
	}
	if got := leadNames(listedProject(t, d, key)); got != "widget-lead" {
		t.Fatalf("the repository's project has leads %q, want widget-lead alone", got)
	}

	if _, err := r.ClearCoordinator(id, "test", time.Time{}); err != nil {
		t.Fatal(err)
	}
	if _, err := r.SetProjectSetting(id, registry.ProjectSettingMCP, registry.ProjectMCPOff, ""); err != nil {
		t.Fatal(err)
	}
	refreshRemotes(t, d, r)
	if stale := listedProject(t, d, id); stale != nil {
		t.Fatalf("with its lead cleared the clone still keeps a project of its own: %+v", stale)
	}
	joined := listedProject(t, d, key)
	if joined == nil || joined.MoveRefused != nil || joined.MCP != registry.ProjectMCPOff || leadNames(joined) != "widget-lead" {
		t.Fatalf("with its lead cleared the clone joins its repository's project carrying its settings: %+v", joined)
	}
}

func TestAPairedHostSaysWhyAFolderThereKeptItsOwnProject(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	server := newFederationNode(t, "server-a")
	clone := testkit.GitRepo(t)
	moveSessions(t, server, clone)
	server.serve(t, nil)
	laptop := newFederationNode(t, "laptop-a")
	laptop.serve(t, nil)
	laptop.start(t, testRoots(server.server))
	server.start(t, testRoots(laptop.server))
	laptop.pair(t, server, "server")
	server.pair(t, laptop, "laptop")

	id := addFolderProject(t, server.daemon, clone)
	key := "repo:github.com/example/widget"
	if _, err := server.reg.SetCoordinator(registry.CoordinatorSpec{ProjectID: key, ProjectRoot: "/elsewhere/widget", Name: "widget-lead", Surface: "claude", Cwd: "/elsewhere/widget"}, registry.CoordinatorChange{}); err != nil {
		t.Fatal(err)
	}
	if _, err := server.reg.SetCoordinator(registry.CoordinatorSpec{ProjectID: id, ProjectRoot: clone, Name: "clone-lead", Surface: "claude", Cwd: clone}, registry.CoordinatorChange{}); err != nil {
		t.Fatal(err)
	}
	testkit.Git(t, clone, "remote", "add", "origin", "https://github.com/example/widget.git")
	server.daemon.discoverCatalog(context.Background())

	onLaptop := func() *dashboardProject {
		for _, project := range laptop.snapshot(t).Projects {
			if strings.HasSuffix(project.ID, "::"+id) {
				return &project
			}
		}
		return nil
	}
	testkit.Eventually(t, "the laptop says why the server's folder kept its own project", 10*time.Second, func() bool {
		project := onLaptop()
		return project != nil && project.MoveRefused != nil && project.MoveRefused.To == key && strings.Contains(project.MoveRefused.Reason, "already has its own lead")
	})

	if _, err := server.reg.ClearCoordinator(id, "test", time.Time{}); err != nil {
		t.Fatal(err)
	}
	server.daemon.discoverCatalog(context.Background())
	testkit.Eventually(t, "the laptop drops the reason once the folder joins its repository's project", 10*time.Second, func() bool {
		for _, project := range laptop.snapshot(t).Projects {
			if project.MoveRefused != nil {
				return false
			}
		}
		return true
	})
}
