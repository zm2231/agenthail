package worktree

import (
	"context"
	"errors"
	"fmt"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
)

type RefusedError struct{ Err error }

func (e RefusedError) Error() string { return e.Err.Error() }
func (e RefusedError) Unwrap() error { return e.Err }

// Begin records the worktree before making it, so a crash between the two
// leaves a row to reconcile rather than a folder nobody tracks. An add that
// fails marks its row failed and returns at once; taking the half-made
// worktree back is the work sweep's, or the next create's at the same place.
func Begin(ctx context.Context, reg *registry.Registry, spec Spec) (Plan, error) {
	release, err := lockRepository(ctx, spec.Cwd)
	if errors.Is(err, ErrNotRepository) {
		return Plan{}, RefusedError{fmt.Errorf("a worktree needs a git repository, and %s is not in one", spec.Cwd)}
	}
	if err != nil {
		return Plan{}, fmt.Errorf("lock the repository's worktrees: %w", err)
	}
	defer release()
	plan, err := resolvePlan(ctx, spec)
	if errors.Is(err, ErrNotRepository) {
		return plan, RefusedError{fmt.Errorf("a worktree needs a git repository, and %s is not in one", spec.Cwd)}
	}
	if err != nil {
		return plan, refusal(ctx, err)
	}
	if err := discardFailedLocked(ctx, reg, plan.WorktreePath); err != nil {
		return plan, fmt.Errorf("take back the failed worktree at %s: %w", plan.WorktreePath, err)
	}
	if err := plan.vacant(ctx); err != nil {
		return plan, refusal(ctx, err)
	}
	if _, found, err := reg.WorkAt(plan.WorktreePath); err != nil {
		return plan, fmt.Errorf("record worktree: %w", err)
	} else if found {
		return plan, RefusedError{fmt.Errorf("a worktree at %s is already recorded", plan.WorktreePath)}
	}
	if spec.Claim != nil {
		spec.Claim(plan.WorktreePath)
	}
	if err := reg.BeginWork(registry.WorkRecord{WorktreePath: plan.WorktreePath, RepoRoot: plan.RepoRoot, Branch: plan.Branch, BaseRef: plan.BaseRef, BaseCommit: plan.BaseCommit}, time.Now()); err != nil {
		return plan, fmt.Errorf("record worktree: %w", err)
	}
	made, err := Add(ctx, plan)
	if err != nil {
		if _, failErr := reg.FailWork(plan.WorktreePath, time.Now()); failErr != nil {
			err = errors.Join(err, fmt.Errorf("mark worktree failed: %w", failErr))
		}
		return plan, fmt.Errorf("make worktree: %w", err)
	}
	return made, nil
}

// refusal is err as a refusal of the request, unless the request ran out of
// time, which a retry may not.
func refusal(ctx context.Context, err error) error {
	if ctx.Err() != nil {
		return errors.Join(ctx.Err(), err)
	}
	return RefusedError{err}
}

// DiscardFailed takes back the worktree of a create that failed, if the
// record at path is still that create's.
func DiscardFailed(ctx context.Context, reg *registry.Registry, record registry.WorkRecord) error {
	release, err := lockRepository(ctx, record.RepoRoot)
	if err != nil {
		return err
	}
	defer release()
	return discardFailedLocked(ctx, reg, record.WorktreePath)
}

func discardFailedLocked(ctx context.Context, reg *registry.Registry, path string) error {
	record, found, err := reg.WorkAt(path)
	if err != nil || !found || !record.Failed() {
		return err
	}
	if err := Discard(ctx, Record{RepoRoot: record.RepoRoot, WorktreePath: record.WorktreePath, Branch: record.Branch, BaseRef: record.BaseRef, BaseCommit: record.BaseCommit}); err != nil {
		return err
	}
	return reg.DropWork(path)
}
