package testkit

import (
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"sync"
	"testing"
	"testing/fstest"
	"time"
)

// Making a repository starts git five times, which was most of what a daemon
// test waited for, so each process makes one and copies it. A test's second
// repository has another root commit than its first, as two projects do.
var madeRepos = struct {
	sync.Mutex
	bases []fstest.MapFS
	given map[testing.TB]int
}{given: map[testing.TB]int{}}

func GitRepo(t testing.TB) string {
	t.Helper()
	repo := filepath.Join(t.TempDir(), "widget")
	madeRepos.Lock()
	defer madeRepos.Unlock()
	nth := madeRepos.given[t]
	madeRepos.given[t]++
	if nth == 0 {
		t.Cleanup(func() {
			madeRepos.Lock()
			defer madeRepos.Unlock()
			delete(madeRepos.given, t)
		})
	}
	if nth < len(madeRepos.bases) {
		if err := os.CopyFS(repo, madeRepos.bases[nth]); err != nil {
			t.Fatal(err)
		}
		return repo
	}
	makeGitRepo(t, repo, nth)
	base := fstest.MapFS{}
	err := fs.WalkDir(os.DirFS(repo), ".", func(path string, entry fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		info, err := entry.Info()
		if err != nil {
			return err
		}
		file := &fstest.MapFile{Mode: info.Mode()}
		if !entry.IsDir() {
			if file.Data, err = os.ReadFile(filepath.Join(repo, path)); err != nil {
				return err
			}
		}
		base[path] = file
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	madeRepos.bases = append(madeRepos.bases, base)
	return repo
}

func makeGitRepo(t testing.TB, repo string, nth int) {
	t.Helper()
	if err := os.MkdirAll(filepath.Join(repo, "src", "lib"), 0700); err != nil {
		t.Fatal(err)
	}
	Git(t, repo, "init", "-b", "main")
	Git(t, repo, "config", "user.email", "test@example.com")
	Git(t, repo, "config", "user.name", "Test")
	if err := os.WriteFile(filepath.Join(repo, "README.md"), []byte("base\n"), 0600); err != nil {
		t.Fatal(err)
	}
	Git(t, repo, "add", "README.md")
	Git(t, repo, "commit", "-m", "base", "--date", time.Now().Add(-time.Duration(nth)*time.Hour).Format(time.RFC3339))
}

// SettleGitFiles moves every file under repo's .git an hour back, as for a
// repository nobody has touched since well before the daemon read it.
func SettleGitFiles(t testing.TB, repo string) {
	t.Helper()
	settled := time.Now().Add(-time.Hour)
	err := filepath.WalkDir(filepath.Join(repo, ".git"), func(path string, entry os.DirEntry, err error) error {
		if err != nil {
			return err
		}
		return os.Chtimes(path, settled, settled)
	})
	if err != nil {
		t.Fatal(err)
	}
}

func Git(t testing.TB, dir string, args ...string) {
	t.Helper()
	command := exec.Command("git", append([]string{"-C", dir}, args...)...)
	if output, err := command.CombinedOutput(); err != nil {
		t.Fatalf("git %v: %v\n%s", args, err, output)
	}
}
