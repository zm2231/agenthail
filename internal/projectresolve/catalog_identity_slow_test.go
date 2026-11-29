package projectresolve

import (
	"context"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/testkit"
)

// slowBranchReads makes git's branch reads hang while slow is set, as git
// can on a loaded machine.
func slowBranchReads(t *testing.T) (slow func(bool)) {
	t.Helper()
	flag := filepath.Join(t.TempDir(), "slow")
	slowGit(t, "symbolic-ref", "[ -f "+shellQuoted(flag)+" ] && exec sleep 30")
	return func(on bool) {
		if !on {
			os.Remove(flag)
		} else if err := os.WriteFile(flag, nil, 0600); err != nil {
			t.Fatal(err)
		}
	}
}

func resolveWithin(cache *CatalogIdentityCache, path string, at time.Time) CatalogIdentity {
	ctx, cancel := context.WithTimeout(context.Background(), time.Second)
	defer cancel()
	return cache.resolve(ctx, path, at, noStoredProject)
}

func sessionPath(t *testing.T, repo string) string {
	t.Helper()
	path, err := catalogSessionPath(repo)
	if err != nil {
		t.Fatal(err)
	}
	return path
}

func TestABranchGitDidNotReadInTimeShowsOnTheNextPass(t *testing.T) {
	repo := testkit.GitRepo(t)
	testkit.SettleGitFiles(t, repo)
	slow := slowBranchReads(t)
	session := surface.Session{Cwd: repo}
	cache := NewCatalogIdentityCache()
	now := time.Now()

	slow(true)
	first := resolveWithin(cache, sessionPath(t, repo), now)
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
	cache := NewCatalogIdentityCache()
	now := time.Now()
	if read := cache.Identity(context.Background(), surface.Session{Cwd: repo}, now, noStoredProject); read.Checkout.Branch != "main" {
		t.Fatalf("read=%+v", read)
	}
	slow(true)
	if kept := resolveWithin(cache, sessionPath(t, repo), now.Add(catalogIdentityTTL)); kept.Project == nil || kept.Checkout.Branch != "main" || !kept.Checkout.IsMain {
		t.Fatalf("a slow git dropped the branch already read: %+v", kept)
	}
}

func TestARepositoryReplacedInPlaceDoesNotShowTheOldBranchWhenGitIsSlow(t *testing.T) {
	repo := testkit.GitRepo(t)
	testkit.SettleGitFiles(t, repo)
	slow := slowBranchReads(t)
	cache := NewCatalogIdentityCache()
	now := time.Now()
	if read := cache.Identity(context.Background(), surface.Session{Cwd: repo}, now, noStoredProject); read.Checkout.Branch != "main" {
		t.Fatalf("read=%+v", read)
	}
	if err := os.RemoveAll(repo); err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(repo, 0700); err != nil {
		t.Fatal(err)
	}
	testkit.Git(t, repo, "init", "-b", "trunk")
	testkit.Git(t, repo, "-c", "user.email=t@example.com", "-c", "user.name=T", "commit", "--allow-empty", "-m", "other")
	testkit.SettleGitFiles(t, repo)
	slow(true)
	if replaced := resolveWithin(cache, sessionPath(t, repo), now.Add(catalogIdentityTTL)); replaced.Checkout.Branch == "main" || replaced.Checkout.IsMain {
		t.Fatalf("the replaced repository showed the old one's branch: %+v", replaced)
	}
}
