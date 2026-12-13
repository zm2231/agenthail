package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"path/filepath"
	"strings"
	"sync"
	"time"

	"github.com/zm2231/agenthail/internal/projectresolve"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/worktree"
)

const (
	isolationWorktree  = "worktree"
	worktreeFailedCode = "worktree_failed"
)

// worktreeCreateTimeout bounds locking the repository, planning and adding a
// worktree, apart from starting the session in it. The slowest add seen took
// 10.5 s, on a nearly full external disk under load.
var worktreeCreateTimeout = 45 * time.Second

func wantsWorktree(request dashboardActionRequest) (bool, error) {
	switch strings.TrimSpace(request.Isolation) {
	case "":
		if strings.TrimSpace(request.Base) != "" && strings.TrimSpace(request.Worktree) == "" {
			return false, invalidRequest("base needs isolation worktree")
		}
		return strings.TrimSpace(request.Worktree) != "", nil
	case isolationWorktree:
		return true, nil
	default:
		return false, invalidRequest("isolation is worktree or empty")
	}
}

// creatingWork is the worktrees whose create is still running in this
// daemon. Only the daemon creates worktrees, so a creating row not held here
// is a crashed create's or one whose start outcome is unknown.
type creatingWork struct {
	mu    sync.Mutex
	paths map[string]int
}

func (c *creatingWork) hold(path string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.paths == nil {
		c.paths = map[string]int{}
	}
	c.paths[path]++
}

func (c *creatingWork) release(path string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.paths[path]--; c.paths[path] <= 0 {
		delete(c.paths, path)
	}
}

func (c *creatingWork) held(path string) bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.paths[path] > 0
}

// beginWork makes the worktree; the release it returns ends the hold that
// keeps the reconcile off it, and is due once the create has returned.
func (d *Daemon) beginWork(ctx context.Context, request dashboardActionRequest, cwd, alias string) (worktree.Plan, func(), error) {
	held := ""
	release := func() {
		if held != "" {
			d.workCreating.release(held)
		}
	}
	holder, err := d.worktreeHolder(cwd)
	if err != nil {
		return worktree.Plan{}, release, actionFailed(http.StatusInternalServerError, "registry_error", err.Error())
	}
	defaults, err := d.worktreeDefaults(cwd)
	if err != nil {
		return worktree.Plan{}, release, actionFailed(http.StatusInternalServerError, "registry_error", err.Error())
	}
	ctx, cancel := context.WithTimeout(ctx, worktreeCreateTimeout)
	defer cancel()
	plan, err := worktree.Begin(ctx, d.Registry, worktree.Spec{Cwd: cwd, Branch: strings.TrimSpace(request.Worktree), Base: strings.TrimSpace(request.Base), DefaultBase: defaults.base, Prefix: defaults.prefix, Name: alias, Holder: holder, Claim: func(path string) {
		d.workCreating.hold(path)
		held = path
	}})
	var refused worktree.RefusedError
	if errors.As(err, &refused) {
		return plan, release, invalidRequest(fmt.Sprintf("worktree: %s", refused.Err))
	}
	if err != nil {
		d.wakeWorkClean()
		return plan, release, actionFailed(http.StatusServiceUnavailable, worktreeFailedCode, err.Error())
	}
	return plan, release, nil
}

type worktreeDefaults struct{ base, prefix string }

// worktreeDefaults reads the worktree settings of the project holding cwd on
// this host, the one making the worktree.
func (d *Daemon) worktreeDefaults(cwd string) (worktreeDefaults, error) {
	project, err := d.sessionProject(surface.Session{Cwd: cwd})
	if err != nil || project == nil {
		return worktreeDefaults{}, err
	}
	var defaults worktreeDefaults
	if defaults.base, err = d.Registry.ProjectSettingValue(project.ID, registry.ProjectSettingWorktreeBase); err != nil {
		return worktreeDefaults{}, fmt.Errorf("read the worktree base of %s: %w", project.DisplayName, err)
	}
	if defaults.prefix, err = d.Registry.ProjectSettingValue(project.ID, registry.ProjectSettingWorktreePrefix); err != nil {
		return worktreeDefaults{}, fmt.Errorf("read the worktree prefix of %s: %w", project.DisplayName, err)
	}
	return defaults, nil
}

// worktreeHolder is the added worktree project holding cwd, whose own
// worktrees folder takes the worktree so the session stays in that project.
func (d *Daemon) worktreeHolder(cwd string) (string, error) {
	records, err := d.Registry.ListProjects()
	if err != nil {
		return "", err
	}
	if resolved, err := filepath.EvalSymlinks(cwd); err == nil {
		cwd = resolved
	}
	if holder := projectresolve.WorktreeProjectHolding(records, cwd); holder != nil {
		return holder.WorkspaceRoot, nil
	}
	return "", nil
}

// abandonWork hands a worktree whose session never started to the work
// sweep, which takes it back off the request's path.
func (d *Daemon) abandonWork(plan worktree.Plan) {
	if _, err := d.Registry.FailWork(plan.WorktreePath, time.Now()); err != nil {
		d.log.Printf("mark worktree %s failed: %s", plan.WorktreePath, err)
	}
	d.wakeWorkClean()
}

// worktreeCeiling moves a ceiling's roots inside the checkout to their places
// in the worktree, so the child works in its worktree and nowhere wider.
func worktreeCeiling(raw json.RawMessage, plan worktree.Plan) (json.RawMessage, error) {
	if len(raw) == 0 {
		return raw, nil
	}
	ceiling, err := parseCeiling(raw)
	if err != nil {
		return nil, err
	}
	for i, root := range ceiling.Roots {
		if moved, ok := plan.Translate(root); ok {
			ceiling.Roots[i] = moved
		}
	}
	return ceiling.encode(), nil
}

func workResult(plan worktree.Plan) map[string]any {
	result := map[string]any{"path": plan.WorktreePath, "branch": plan.Branch, "base": plan.BaseRef}
	if plan.Behind > 0 {
		result["behind"] = plan.Behind
	}
	return result
}
