package projectresolve

import (
	"context"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/testkit"
)

// slowBranchReads puts a git on PATH whose branch reads hang while slow is
// set, as git can on a loaded machine.
func slowBranchReads(t *testing.T) (slow func(bool)) {
	t.Helper()
	real, err := exec.LookPath("git")
	if err != nil {
		t.Fatal(err)
	}
	bin := t.TempDir()
	flag := filepath.Join(bin, "slow")
	script := fmt.Sprintf("#!/bin/sh\nif [ -f %q ]; then\n  for arg in \"$@\"; do\n    if [ \"$arg\" = symbolic-ref ]; then exec sleep 30; fi\n  done\nfi\nexec %q \"$@\"\n", flag, real)
	if err := os.WriteFile(filepath.Join(bin, "git"), []byte(script), 0700); err != nil {
		t.Fatal(err)
	}
	t.Setenv("PATH", bin+string(os.PathListSeparator)+os.Getenv("PATH"))
	return func(on bool) {
		if !on {
			os.Remove(flag)
		} else if err := os.WriteFile(flag, nil, 0600); err != nil {
			t.Fatal(err)
		}
	}
}

func identityWithin(cache *CatalogIdentityCache, session surface.Session, at time.Time, budget time.Duration) CatalogIdentity {
	ctx, cancel := context.WithTimeout(context.Background(), budget)
	defer cancel()
	return cache.Identity(ctx, session, at, noStoredProject)
}

func TestABranchGitDidNotReadInTimeShowsOnTheNextPass(t *testing.T) {
	repo := testkit.GitRepo(t)
	testkit.SettleGitFiles(t, repo)
	slow := slowBranchReads(t)
	session := surface.Session{Cwd: repo}
	cache := NewCatalogIdentityCache()
	now := time.Now()

	slow(true)
	first := identityWithin(cache, session, now, 500*time.Millisecond)
	if first.Project == nil || first.Checkout.Branch != "" {
		t.Fatalf("first=%+v", first)
	}
	slow(false)
	next := now.Add(time.Second)
	cache.Identity(context.Background(), session, next, noStoredProject)
	cache.Wait()
	if again := cache.Identity(context.Background(), session, next, noStoredProject); again.Checkout.Branch != "main" || !again.Checkout.IsMain || again.Problem != "" {
		t.Fatalf("the branch git answered on the next pass was not shown: %+v", again)
	}
}

func TestACheckoutGitDidNotReadInTimeKeepsTheBranchLastRead(t *testing.T) {
	repo := testkit.GitRepo(t)
	testkit.SettleGitFiles(t, repo)
	slow := slowBranchReads(t)
	session := surface.Session{Cwd: repo}
	cache := NewCatalogIdentityCache()
	now := time.Now()
	if read := cache.Identity(context.Background(), session, now, noStoredProject); read.Checkout.Branch != "main" {
		t.Fatalf("read=%+v", read)
	}
	testkit.Git(t, repo, "config", "agenthail.test", "moved")
	slow(true)
	if kept := identityWithin(cache, session, now.Add(time.Second), 500*time.Millisecond); kept.Project == nil || kept.Checkout.Branch != "main" || !kept.Checkout.IsMain {
		t.Fatalf("a slow git dropped the branch already read: %+v", kept)
	}
}
