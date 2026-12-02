package prwatch

import (
	"context"
	"errors"
	"time"

	"github.com/zm2231/agenthail/internal/github"
	"github.com/zm2231/agenthail/internal/registry"
)

// A summary stored before required and optional failures were told apart may still read failing; this rereads only the summary and wakes no one.
func (w *Watcher) RefreshFailingChecks(ctx context.Context) error {
	w.reads.Lock()
	defer w.finishReads(ctx)
	ctx, cancel := context.WithTimeout(ctx, prSweepTimeout)
	defer cancel()
	rows, err := w.store.OpenPRsWithChecks("failing")
	if err != nil || len(rows) == 0 {
		return err
	}
	byHost := map[string][]registry.SessionPR{}
	for _, row := range rows {
		if repo, ok := github.ParseRepo(row.Repo); ok {
			byHost[repo.Host] = append(byHost[repo.Host], row)
		}
	}
	var failures []error
	now, problemChanged := time.Now(), false
	defer func() {
		if problemChanged {
			w.host.RowsChanged()
		}
	}()
	for host, hostRows := range byHost {
		if !w.state.ready(host, now) {
			continue
		}
		var refs []github.Ref
		seen := map[github.Ref]bool{}
		for _, row := range hostRows {
			if ref := prRef(row); !seen[ref] {
				seen[ref] = true
				refs = append(refs, ref)
			}
		}
		watch, err := w.host.GitHub().Watch(ctx, host, refs, nil)
		problemChanged = w.state.record(host, now, watch, err) || problemChanged
		if err != nil {
			failures = append(failures, err)
			continue
		}
		for _, row := range hostRows {
			status, found := watch.Statuses[prRef(row)]
			if !found || status.State != "open" || status.HeadSHA != row.HeadSHA {
				continue
			}
			checks := checkSummary(status.Checks)
			if checks == row.Checks {
				continue
			}
			if _, err := w.host.ChangePRs(func(r *registry.Registry) (bool, error) {
				return r.SetPRChecks(row, checks)
			}); err != nil {
				failures = append(failures, err)
			}
		}
	}
	return errors.Join(failures...)
}
