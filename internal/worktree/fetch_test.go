package worktree

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func staleCheckout(t *testing.T) (checkout, tip string) {
	t.Helper()
	checkout = repository(t)
	run(t, checkout, "checkout", "--quiet", "-b", "old-work")
	other := filepath.Join(t.TempDir(), "other")
	run(t, checkout, "clone", "--quiet", run(t, checkout, "remote", "get-url", "origin"), other)
	if err := os.WriteFile(filepath.Join(other, "later.go"), []byte("package main\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	run(t, other, "add", ".")
	run(t, other, "commit", "--quiet", "-m", "later")
	run(t, other, "push", "--quiet", "origin", "HEAD:main")
	return checkout, run(t, other, "rev-parse", "HEAD")
}

func TestTheProjectsDefaultBaseIsFetchedBeforeTheWorktreeStartsFromIt(t *testing.T) {
	checkout, tip := staleCheckout(t)
	if run(t, checkout, "rev-parse", "origin/main") == tip {
		t.Fatal("the fixture's checkout already has the remote's tip")
	}
	plan := made(t, Spec{Cwd: checkout, Name: "@worker", DefaultBase: "origin/main", Prefix: "zm/"})
	if plan.BaseRef != "origin/main" || plan.BaseCommit != tip || plan.Branch != "zm/worker" {
		t.Fatalf("plan %+v, want origin/main at %s on zm/worker", plan, tip)
	}
	if head := run(t, plan.WorktreePath, "rev-parse", "HEAD"); head != tip {
		t.Fatalf("the worktree is at %s, want the remote's tip %s", head, tip)
	}
}

func TestAnExplicitBaseWinsOverTheProjectsDefault(t *testing.T) {
	checkout, tip := staleCheckout(t)
	head := run(t, checkout, "rev-parse", "HEAD")
	plan := made(t, Spec{Cwd: checkout, Branch: "ah/explicit", Base: "old-work", DefaultBase: "origin/main"})
	if plan.BaseRef != "old-work" || plan.BaseCommit != head {
		t.Fatalf("plan %+v, want old-work at %s", plan, head)
	}
	if run(t, checkout, "rev-parse", "origin/main") == tip {
		t.Fatal("an explicit base fetched the project's default")
	}
}

func TestALocalDefaultBaseIsUsedWithoutAFetch(t *testing.T) {
	checkout, _ := staleCheckout(t)
	run(t, checkout, "remote", "set-url", "origin", filepath.Join(t.TempDir(), "gone"))
	plan := made(t, Spec{Cwd: checkout, Branch: "ah/local", DefaultBase: "main"})
	if plan.BaseRef != "main" || plan.BaseCommit != run(t, checkout, "rev-parse", "main") {
		t.Fatalf("plan %+v", plan)
	}
}

func TestAFailedFetchRefusesTheWorktreeAndSaysHowToStartElsewhere(t *testing.T) {
	checkout, _ := staleCheckout(t)
	run(t, checkout, "remote", "set-url", "origin", filepath.Join(t.TempDir(), "gone"))
	_, err := NewPlan(context.Background(), Spec{Cwd: checkout, Branch: "ah/offline", DefaultBase: "origin/main"})
	if err == nil {
		t.Fatal("a worktree started from a base whose fetch failed")
	}
	for _, want := range []string{"fetch origin main for the project's default base origin/main failed: ", "pass base to start elsewhere"} {
		if !strings.Contains(err.Error(), want) {
			t.Fatalf("error %q lacks %q", err, want)
		}
	}
	if branchExists(t, checkout, "ah/offline") {
		t.Fatal("a refused worktree left its branch")
	}
}
