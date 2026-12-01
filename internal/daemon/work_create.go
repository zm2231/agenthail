package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"path/filepath"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/projectresolve"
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

func (d *Daemon) beginWork(ctx context.Context, request dashboardActionRequest, cwd, alias string) (worktree.Plan, error) {
	holder, err := d.worktreeHolder(cwd)
	if err != nil {
		return worktree.Plan{}, actionFailed(http.StatusInternalServerError, "registry_error", err.Error())
	}
	ctx, cancel := context.WithTimeout(ctx, worktreeCreateTimeout)
	defer cancel()
	plan, err := worktree.Begin(ctx, d.Registry, worktree.Spec{Cwd: cwd, Branch: strings.TrimSpace(request.Worktree), Base: strings.TrimSpace(request.Base), Name: alias, Holder: holder})
	var refused worktree.RefusedError
	if errors.As(err, &refused) {
		return plan, invalidRequest(fmt.Sprintf("worktree: %s", refused.Err))
	}
	if err != nil {
		d.wakeWorkClean()
		return plan, actionFailed(http.StatusServiceUnavailable, worktreeFailedCode, err.Error())
	}
	return plan, nil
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
