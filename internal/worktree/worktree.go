// Package worktree makes the git worktree a task runs in and removes it when
// the task is done, keeping any work that is not safe elsewhere.
package worktree

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
)

// Dir is the folder in a main checkout that holds the worktrees Agenthail makes.
const Dir = ".worktrees"

type Spec struct {
	Cwd    string
	Branch string
	Base   string
	// DefaultBase is the project's base for a spawn given none; a remote's
	// branch is fetched before the worktree starts from it.
	DefaultBase string
	// Prefix starts a branch named after Name; empty is "ah/".
	Prefix string
	Name   string
	// Holder is a checkout of the same repository whose worktrees folder
	// takes the worktree, and which then stands for the repository in the
	// plan's RepoRoot; the main checkout when empty or of another repository.
	Holder string
	// Claim, when set, is told the worktree's path before its record is
	// written, so a reconcile can tell a create still running from a crashed one.
	Claim func(path string)
}

// Plan is a worktree resolved but not yet made: nothing on disk has changed.
type Plan struct {
	RepoRoot     string
	Toplevel     string
	WorktreePath string
	Cwd          string
	Branch       string
	BaseRef      string
	BaseCommit   string
	// Behind counts the commits the base's branch is behind its upstream,
	// when the base defaulted to HEAD.
	Behind int
}

var ErrNotRepository = errors.New("the folder is not in a git repository")

func NewPlan(ctx context.Context, spec Spec) (Plan, error) {
	plan, err := resolvePlan(ctx, spec)
	if err != nil {
		return Plan{}, err
	}
	if err := plan.vacant(ctx); err != nil {
		return Plan{}, err
	}
	return plan, nil
}

// resolvePlan names the worktree without checking that its branch and folder
// are free.
func resolvePlan(ctx context.Context, spec Spec) (Plan, error) {
	cwd, err := filepath.EvalSymlinks(spec.Cwd)
	if err != nil {
		return Plan{}, err
	}
	toplevel, err := git(ctx, cwd, "rev-parse", "--show-toplevel")
	if err != nil {
		return Plan{}, ErrNotRepository
	}
	main, err := mainWorktree(ctx, cwd, toplevel)
	if err != nil {
		return Plan{}, err
	}
	plan := Plan{RepoRoot: main, Toplevel: toplevel, Branch: spec.Branch}
	if spec.Holder != "" && sameRepository(ctx, cwd, spec.Holder) {
		plan.RepoRoot = spec.Holder
	}
	if plan.Branch == "" {
		plan.Branch = defaultBranch(spec.Prefix, spec.Name)
	}
	if _, err := git(ctx, cwd, "check-ref-format", "--branch", plan.Branch); err != nil {
		return Plan{}, fmt.Errorf("%q is not a valid branch name", plan.Branch)
	}
	switch {
	case spec.Base == "" && spec.DefaultBase != "":
		if err := fetchBase(ctx, cwd, spec.DefaultBase); err != nil {
			return Plan{}, err
		}
		if plan.BaseCommit, err = git(ctx, cwd, "rev-parse", "--verify", spec.DefaultBase+"^{commit}"); err != nil {
			return Plan{}, fmt.Errorf("the project's default base %s is not a commit here", spec.DefaultBase)
		}
		plan.BaseRef = spec.DefaultBase
	case spec.Base == "":
		if plan.BaseCommit, err = git(ctx, cwd, "rev-parse", "--verify", "HEAD^{commit}"); err != nil {
			return Plan{}, fmt.Errorf("the checkout has no commit to start from: %w", err)
		}
		plan.BaseRef, _ = git(ctx, cwd, "symbolic-ref", "--quiet", "--short", "HEAD")
		if plan.BaseRef == "" {
			plan.BaseRef = plan.BaseCommit
		} else if behind, err := git(ctx, cwd, "rev-list", "--count", "HEAD..@{upstream}"); err == nil {
			plan.Behind, _ = strconv.Atoi(behind)
		}
	default:
		if plan.BaseCommit, err = git(ctx, cwd, "rev-parse", "--verify", spec.Base+"^{commit}"); err != nil {
			return Plan{}, fmt.Errorf("base %s is not a commit here", spec.Base)
		}
		plan.BaseRef = spec.Base
	}
	plan.WorktreePath = filepath.Join(plan.RepoRoot, Dir, Slug(plan.Branch))
	if plan.Cwd, _ = plan.Translate(cwd); plan.Cwd == "" {
		plan.Cwd = plan.WorktreePath
	}
	return plan, nil
}

func (p Plan) vacant(ctx context.Context) error {
	if exists, err := gitOK(ctx, p.RepoRoot, "show-ref", "--verify", "--quiet", "refs/heads/"+p.Branch); err != nil || exists {
		return errors.Join(err, fmt.Errorf("branch %s already exists", p.Branch))
	}
	if _, err := os.Lstat(p.WorktreePath); err == nil {
		return fmt.Errorf("%s already exists", p.WorktreePath)
	}
	return nil
}

// Translate is the folder in the worktree at the same place a folder holds in
// the checkout it was made from; false for a folder outside that checkout.
func (p Plan) Translate(path string) (string, bool) {
	rel, err := filepath.Rel(p.Toplevel, path)
	if err != nil || rel == ".." || strings.HasPrefix(rel, ".."+string(filepath.Separator)) {
		return "", false
	}
	return filepath.Join(p.WorktreePath, rel), true
}

// Add makes the planned worktree and branch, and has the main checkout ignore
// the worktrees folder. The session starts in the planned folder, or the
// worktree's top when that folder is not in the base commit.
func Add(ctx context.Context, plan Plan) (Plan, error) {
	if err := excludeWorktrees(ctx, plan.RepoRoot); err != nil {
		return plan, err
	}
	if _, err := git(ctx, plan.RepoRoot, "worktree", "add", "--quiet", "-b", plan.Branch, plan.WorktreePath, plan.BaseCommit); err != nil {
		return plan, err
	}
	if info, err := os.Stat(plan.Cwd); err != nil || !info.IsDir() {
		plan.Cwd = plan.WorktreePath
	}
	return plan, nil
}

// Discard takes back a worktree Add made, or began to make, for a session
// that never started: its folder, git's record of it even while locked, and
// its branch while that is still at the base commit. An add killed midway
// leaves a worktree git refuses to remove without double force, or one whose
// folder has no .git file yet, which git does not take as a worktree at all.
func Discard(ctx context.Context, record Record) error {
	if err := madeHere(record); err != nil {
		return err
	}
	if err := os.RemoveAll(record.WorktreePath); err != nil {
		return err
	}
	if _, known, err := listed(ctx, record); err != nil {
		return err
	} else if known {
		if _, err := git(ctx, record.RepoRoot, "worktree", "remove", "--force", "--force", record.WorktreePath); err != nil {
			return err
		}
	}
	if tip, err := git(ctx, record.RepoRoot, "rev-parse", "--verify", "--quiet", "refs/heads/"+record.Branch); err == nil && tip == record.BaseCommit {
		if _, err := git(ctx, record.RepoRoot, "branch", "-D", record.Branch); err != nil {
			return err
		}
	}
	return nil
}

// AddFinished is whether git finished adding the worktree: its folder is
// there and git lists it, no longer locked "initializing" as an add in
// progress or killed leaves it. A session starts only after the add.
func AddFinished(ctx context.Context, record Record) (bool, error) {
	if _, err := os.Stat(record.WorktreePath); os.IsNotExist(err) {
		return false, nil
	} else if err != nil {
		return false, err
	}
	entry, known, err := listed(ctx, record)
	if err != nil || !known {
		return false, err
	}
	return !slices.Contains(entry, "locked initializing"), nil
}

// listed is git's porcelain entry for the worktree, which git records under
// the real path of the folder it was given.
func listed(ctx context.Context, record Record) ([]string, bool, error) {
	out, err := git(ctx, record.RepoRoot, "worktree", "list", "--porcelain")
	if err != nil {
		return nil, false, err
	}
	paths := []string{record.WorktreePath}
	if dir, err := filepath.EvalSymlinks(filepath.Dir(record.WorktreePath)); err == nil {
		paths = append(paths, filepath.Join(dir, filepath.Base(record.WorktreePath)))
	}
	for block := range strings.SplitSeq(out, "\n\n") {
		lines := strings.Split(block, "\n")
		if path, ok := strings.CutPrefix(lines[0], "worktree "); ok && slices.Contains(paths, path) {
			return lines, true, nil
		}
	}
	return nil, false, nil
}

// mainWorktree is the repository's main checkout. A submodule's git
// directory lives in its superproject's, so its checkout comes from
// core.worktree rather than beside that directory.
func mainWorktree(ctx context.Context, cwd, toplevel string) (string, error) {
	paths, err := git(ctx, cwd, "rev-parse", "--path-format=absolute", "--git-dir", "--git-common-dir")
	if err != nil {
		return "", err
	}
	gitDir, common, _ := strings.Cut(paths, "\n")
	if gitDir == common {
		return toplevel, nil
	}
	if filepath.Base(common) == ".git" {
		return filepath.Dir(common), nil
	}
	if configured, err := git(ctx, cwd, "--git-dir="+common, "config", "core.worktree"); err == nil && configured != "" {
		if !filepath.IsAbs(configured) {
			configured = filepath.Join(common, configured)
		}
		return filepath.EvalSymlinks(configured)
	}
	return "", fmt.Errorf("the repository has no main checkout to hold worktrees")
}

func sameRepository(ctx context.Context, left, right string) bool {
	leftCommon, err := git(ctx, left, "rev-parse", "--path-format=absolute", "--git-common-dir")
	if err != nil {
		return false
	}
	rightCommon, err := git(ctx, right, "rev-parse", "--path-format=absolute", "--git-common-dir")
	return err == nil && leftCommon == rightCommon
}

// excludeWorktrees keeps the worktrees folder out of the main checkout's
// status through its local exclude file, never the repository's .gitignore.
func excludeWorktrees(ctx context.Context, repoRoot string) error {
	if ignored, err := gitOK(ctx, repoRoot, "check-ignore", "--quiet", Dir+"/probe"); err != nil || ignored {
		return err
	}
	exclude, err := git(ctx, repoRoot, "rev-parse", "--path-format=absolute", "--git-path", "info/exclude")
	if err != nil {
		return err
	}
	if err := os.MkdirAll(filepath.Dir(exclude), 0o755); err != nil {
		return err
	}
	current, err := os.ReadFile(exclude)
	if err != nil && !os.IsNotExist(err) {
		return err
	}
	line := "/" + Dir + "/\n"
	if len(current) > 0 && current[len(current)-1] != '\n' {
		line = "\n" + line
	}
	file, err := os.OpenFile(exclude, os.O_APPEND|os.O_CREATE|os.O_WRONLY, 0o644)
	if err != nil {
		return err
	}
	if _, err := file.WriteString(line); err != nil {
		file.Close()
		return err
	}
	return file.Close()
}

func defaultBranch(prefix, name string) string {
	name = strings.TrimPrefix(strings.TrimSpace(name), "@")
	if name == "" {
		buf := make([]byte, 4)
		_, _ = rand.Read(buf)
		name = hex.EncodeToString(buf)
	}
	if prefix == "" {
		prefix = "ah/"
	}
	return prefix + name
}

// Slug is the folder name for a branch: its slashes become dashes.
func Slug(branch string) string {
	return strings.ReplaceAll(branch, "/", "-")
}
