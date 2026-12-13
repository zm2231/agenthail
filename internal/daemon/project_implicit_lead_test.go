package daemon

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/projectresolve"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/testkit"
)

func folderProjectID(t *testing.T, r *registry.Registry, folder string) string {
	t.Helper()
	project, err := projectresolve.ResolvePathProject(context.Background(), r, folder)
	if err != nil || project == nil {
		t.Fatalf("resolve %s: %+v %v", folder, project, err)
	}
	return project.ID
}

func ledFolder(t *testing.T, r *registry.Registry, name string) string {
	t.Helper()
	folder, err := projectresolve.CanonicalCatalogPath(testkit.GitRepo(t))
	if err != nil {
		t.Fatal(err)
	}
	if _, err := r.SetCoordinator(registry.CoordinatorSpec{ProjectID: projectresolve.CatalogImplicitProjectID(folder), ProjectRoot: folder, Name: name, Surface: "claude", Cwd: folder}, registry.CoordinatorChange{}); err != nil {
		t.Fatal(err)
	}
	return folder
}

func TestALeadOnANeverAddedFolderStaysWithItWhenItsRemoteIsAddedChangedAndRemoved(t *testing.T) {
	for name, setup := range map[string]func(t *testing.T) (*Daemon, *registry.Registry, string){
		"with sessions": func(t *testing.T) (*Daemon, *registry.Registry, string) {
			d, r, _, repo := projectsFixture(t)
			if response := runDashboardAction(t, d, `{"action":"coordinator-set","sessionId":"from","name":"captain"}`); response.Code != 200 {
				t.Fatalf("set: %d %s", response.Code, response.Body)
			}
			folder, err := projectresolve.CanonicalCatalogPath(repo)
			if err != nil {
				t.Fatal(err)
			}
			return d, r, folder
		},
		"without sessions": func(t *testing.T) (*Daemon, *registry.Registry, string) {
			d, r, _, _ := projectsFixture(t)
			return d, r, ledFolder(t, r, "captain")
		},
	} {
		t.Run(name, func(t *testing.T) {
			d, r, folder := setup(t)
			if _, err := r.SetProjectSetting(projectresolve.CatalogImplicitProjectID(folder), registry.ProjectSettingMCP, registry.ProjectMCPOff, ""); err != nil {
				t.Fatal(err)
			}
			if response := runDashboardAction(t, d, `{"action":"project-archive","projectId":"`+projectresolve.CatalogImplicitProjectID(folder)+`"}`); response.Code != 200 {
				t.Fatalf("archive: %d %s", response.Code, response.Body)
			}
			for _, step := range []struct {
				name string
				git  []string
				want string
			}{
				{"gains a remote", []string{"remote", "add", "origin", "https://github.com/example/widget.git"}, "repo:github.com/example/widget"},
				{"changes its remote", []string{"remote", "set-url", "origin", "https://github.com/example/gadget.git"}, "repo:github.com/example/gadget"},
				{"loses its remote", []string{"remote", "remove", "origin"}, "repo:github.com/example/gadget"},
			} {
				testkit.Git(t, folder, step.git...)
				d.discoverCatalog(context.Background())
				if got := folderProjectID(t, r, folder); got != step.want {
					t.Fatalf("after the folder %s it is project %q, want %q", step.name, got, step.want)
				}
				project := listedProject(t, d, step.want)
				if got := leadNames(project); got != "captain" {
					t.Fatalf("after the folder %s, project %s has leads %q, want captain", step.name, step.want, got)
				}
				if !project.Archived {
					t.Fatalf("after the folder %s, project %s is no longer archived", step.name, step.want)
				}
				if project.MCP != registry.ProjectMCPOff {
					t.Fatalf("after the folder %s, the project's terminal sessions setting is %q, want off", step.name, project.MCP)
				}
			}
		})
	}
}

func TestAnotherRepositoryAtAFolderDoesNotInheritTheKeyItsRemoteLeft(t *testing.T) {
	d, r, _, _ := projectsFixture(t)
	folder := ledFolder(t, r, "captain")
	testkit.Git(t, folder, "remote", "add", "origin", "https://github.com/example/widget.git")
	d.discoverCatalog(context.Background())
	testkit.Git(t, folder, "remote", "remove", "origin")
	d.discoverCatalog(context.Background())
	if got := folderProjectID(t, r, folder); got != "repo:github.com/example/widget" {
		t.Fatalf("the folder without its remote is %q, want the key it had", got)
	}

	reinit := func(commit bool) {
		if err := os.RemoveAll(filepath.Join(folder, ".git")); err != nil {
			t.Fatal(err)
		}
		testkit.Git(t, folder, "init", "-b", "main")
		if commit {
			testkit.Git(t, folder, "-c", "user.email=test@example.com", "-c", "user.name=Test", "commit", "--allow-empty", "-m", "another history")
		}
		d.discoverCatalog(context.Background())
	}
	reinit(false)
	if got := folderProjectID(t, r, folder); got != projectresolve.CatalogImplicitProjectID(folder) {
		t.Fatalf("an empty repository at the folder is %q, want a project of its own", got)
	}
	reinit(true)
	if got := folderProjectID(t, r, folder); got != projectresolve.CatalogImplicitProjectID(folder) {
		t.Fatalf("another repository at the folder is %q, want a project of its own", got)
	}
}

func TestANeverAddedFolderWhoseRepositoryHasItsOwnLeadKeepsItsLeadAndSaysWhy(t *testing.T) {
	d, r, _, _ := projectsFixture(t)
	key := "repo:github.com/example/widget"
	if _, err := r.SetCoordinator(registry.CoordinatorSpec{ProjectID: key, ProjectRoot: "/elsewhere/widget", Name: "widget-lead", Surface: "claude", Cwd: "/elsewhere/widget"}, registry.CoordinatorChange{}); err != nil {
		t.Fatal(err)
	}
	folder := ledFolder(t, r, "clone-lead")
	id := projectresolve.CatalogImplicitProjectID(folder)

	testkit.Git(t, folder, "remote", "add", "origin", "https://github.com/example/widget.git")
	d.discoverCatalog(context.Background())
	kept := listedProject(t, d, id)
	if got := leadNames(kept); got != "clone-lead" {
		t.Fatalf("the folder's own project has leads %q, want clone-lead", got)
	}
	if kept.MoveRefused == nil || kept.MoveRefused.To != key || !strings.Contains(kept.MoveRefused.Reason, "already has its own lead") {
		t.Fatalf("the folder's own project says %+v, want why it kept its lead apart", kept.MoveRefused)
	}

	if _, err := r.ClearCoordinator(key, "test", time.Time{}); err != nil {
		t.Fatal(err)
	}
	d.discoverCatalog(context.Background())
	if got := leadNames(listedProject(t, d, key)); got != "clone-lead" {
		t.Fatalf("with the repository's own lead cleared, its leads are %q, want clone-lead carried over", got)
	}
}
