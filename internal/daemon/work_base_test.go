package daemon

import (
	"fmt"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func movedOnCheckout(t *testing.T) (checkout, tip string) {
	t.Helper()
	checkout = pushedCheckout(t)
	gitIn(t, checkout, "checkout", "--quiet", "-b", "old-work")
	other := filepath.Join(t.TempDir(), "other")
	gitIn(t, checkout, "clone", "--quiet", gitIn(t, checkout, "remote", "get-url", "origin"), other)
	if err := os.WriteFile(filepath.Join(other, "later.go"), []byte("package main\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	gitIn(t, other, "add", ".")
	gitIn(t, other, "commit", "--quiet", "-m", "later")
	gitIn(t, other, "push", "--quiet", "origin", "HEAD:main")
	return checkout, gitIn(t, other, "rev-parse", "HEAD")
}

func setWorktreeSettings(t *testing.T, d *Daemon, checkout, base, prefix string) {
	t.Helper()
	project, err := d.sessionProject(surface.Session{Cwd: checkout})
	if err != nil || project == nil {
		t.Fatalf("project of %s: %v %v", checkout, project, err)
	}
	for setting, value := range map[string]string{registry.ProjectSettingWorktreeBase: base, registry.ProjectSettingWorktreePrefix: prefix} {
		if code, answer := workAction(t, d, map[string]any{"action": "project-setting", "projectId": project.ID, "setting": setting, "value": value}); code != http.StatusOK {
			t.Fatalf("set %s: %d %v", setting, code, answer)
		}
	}
}

func TestAWorktreeSessionStartsFromItsProjectsFetchedDefaultBase(t *testing.T) {
	checkout, tip := movedOnCheckout(t)
	d, _, _, _, _ := daemonFixture(t)
	setWorktreeSettings(t, d, checkout, "origin/main", "zm/")
	code, answer := workAction(t, d, map[string]any{"action": "session-create", "surface": "codex", "message": "Build", "cwd": checkout, "isolation": "worktree", "alias": "builder"})
	if code != http.StatusCreated {
		t.Fatal(code, answer)
	}
	work := answer["worktree"].(map[string]any)
	if work["base"] != "origin/main" || work["branch"] != "zm/builder" {
		t.Fatalf("worktree %v, want zm/builder from origin/main", work)
	}
	if head := gitIn(t, work["path"].(string), "rev-parse", "HEAD"); head != tip {
		t.Fatalf("the worktree is at %s, want origin's tip %s", head, tip)
	}

	gitIn(t, checkout, "remote", "set-url", "origin", filepath.Join(t.TempDir(), "gone"))
	code, answer = workAction(t, d, map[string]any{"action": "session-create", "surface": "codex", "message": "Build", "cwd": checkout, "isolation": "worktree", "alias": "offline"})
	if failure, _ := answer["error"].(map[string]any); code != http.StatusBadRequest || !strings.Contains(fmt.Sprint(failure["message"]), "worktree: fetch origin main for the project's default base origin/main failed: ") {
		t.Fatalf("a failed fetch: %d %v", code, answer)
	}
}

func TestAWorktreeSessionOnAnotherHostStartsFromThatHostsSetting(t *testing.T) {
	local, remote, _ := pairedFederation(t)
	checkout, tip := movedOnCheckout(t)
	setWorktreeSettings(t, remote.daemon, checkout, "origin/main", "")
	response := local.request(t, http.MethodPost, "/api/v1/actions", map[string]any{"action": "session-create", "host": "vps", "surface": "codex", "message": "Build", "cwd": checkout, "isolation": "worktree", "alias": "far"})
	if response.Code != http.StatusCreated {
		t.Fatalf("status=%d body=%s", response.Code, response.Body.String())
	}
	path := filepath.Join(checkout, ".worktrees", "ah-far")
	if head := gitIn(t, path, "rev-parse", "HEAD"); head != tip {
		t.Fatalf("the worktree is at %s, want origin's tip %s", head, tip)
	}
}
