package prwatch

import (
	"context"
	"errors"
	"time"

	"github.com/zm2231/agenthail/internal/github"
	"github.com/zm2231/agenthail/internal/registry"
)

// Summaries stored before optional failures were told apart may still read failing: reread each once per start, retrying until it lands, waking no one.
func (w *Watcher) RefreshFailingChecks(ctx context.Context) error {
	w.reads.Lock()
	defer w.finishReads(ctx)
	ctx, cancel := context.WithTimeout(ctx, prSweepTimeout)
	defer cancel()
	rows, err := w.store.OpenPRsWithChecks("failing")
	if err != nil {
		return err
	}
	if w.stale == nil {
		w.stale = map[prKey]bool{}
		for _, row := range rows {
			w.stale[keyOf(row)] = true
		}
	}
	failing := map[prKey]bool{}
	for _, row := range rows {
		failing[keyOf(row)] = true
	}
	for key := range w.stale {
		if !failing[key] {
			delete(w.stale, key)
		}
	}
	byHost := map[string][]registry.SessionPR{}
	for _, row := range rows {
		if repo, ok := github.ParseRepo(row.Repo); ok && w.stale[keyOf(row)] {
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
			checks := checkSummary(status.Checks)
			if !found || status.State == "open" && checks == row.Checks {
				delete(w.stale, keyOf(row))
				continue
			}
			if row.Watch && (status.State != "open" || status.HeadSHA != row.HeadSHA) {
				continue
			}
			written, err := w.host.ChangePRs(func(r *registry.Registry) (bool, error) {
				return r.SetPRStatus(row, status.State, checks)
			})
			if err != nil {
				failures = append(failures, err)
			}
			if written {
				delete(w.stale, keyOf(row))
			}
		}
	}
	return errors.Join(failures...)
}

func (w *Watcher) RefreshPending() bool {
	w.reads.Lock()
	defer w.reads.Unlock()
	return w.stale == nil || len(w.stale) > 0
}

func keyOf(row registry.SessionPR) prKey {
	return prKey{sessionID: row.SessionID, repo: row.Repo, number: row.Number}
}
