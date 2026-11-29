package prwatch

import (
	"time"

	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/registry"
)

// Link records a pull request against a session and logs it to the one work
// item it is for. That item is the one the link names, by ledger and id, else
// the session's only item in progress; with neither, the pull request is
// logged nowhere.
// explicit is a link someone asked for, which turns the watch on and may name
// the item of a pull request already linked.
func (w *Watcher) Link(link registry.SessionPR, explicit bool) error {
	named := link.ItemID != ""
	link.ItemFrom = registry.PRItemNamed
	if !named {
		link.ItemLedger, link.ItemID = w.host.OnlyActiveItem(link.SessionID)
		link.ItemFrom = registry.PRItemOnlyInProgress
	}
	if link.ItemID == "" {
		link.ItemLedger, link.ItemFrom = "", ""
	}
	var moved registry.SessionPR
	linked, err := w.host.ChangePRs(func(r *registry.Registry) (bool, error) { return r.LinkPR(link, explicit, time.Now()) })
	if err == nil && !linked && named && explicit {
		linked, err = w.host.ChangePRs(func(r *registry.Registry) (bool, error) {
			before, found, err := r.SessionPR(link.SessionID, link.Repo, link.Number)
			if err != nil || !found {
				return false, err
			}
			moved = before
			return r.SetPRItem(link.SessionID, link.Repo, link.Number, link.ItemLedger, link.ItemID)
		})
	}
	if err != nil || !linked {
		return err
	}
	if moved.ItemLedger != link.ItemLedger || moved.ItemID != link.ItemID {
		w.host.LogItem(link.SessionID, moved.ItemLedger, moved.ItemID, ledger.PRLine(ledger.PRUnlinked, link.URL))
	}
	w.host.LogItem(link.SessionID, link.ItemLedger, link.ItemID, ledger.PRLine(stateMark(link.State), link.URL))
	return nil
}

// Unlink hides a session's pull request, stops watching it and unties it from
// the work item it was logged to. False when the session had it unlinked.
func (w *Watcher) Unlink(sessionID, repo string, number int) (bool, error) {
	var unlinked registry.SessionPR
	changed, err := w.host.ChangePRs(func(r *registry.Registry) (bool, error) {
		before, found, err := r.SessionPR(sessionID, repo, number)
		if err != nil || !found {
			return false, err
		}
		unlinked = before
		return r.UnlinkPR(sessionID, repo, number)
	})
	if err == nil && changed {
		w.host.LogItem(sessionID, unlinked.ItemLedger, unlinked.ItemID, ledger.PRLine(ledger.PRUnlinked, unlinked.URL))
	}
	return changed, err
}

func stateMark(state string) ledger.PRMark {
	switch state {
	case "merged":
		return ledger.PRMerged
	case "closed":
		return ledger.PRClosed
	}
	return ledger.PROpened
}

func outcomeLine(before, after registry.SessionPR) string {
	switch {
	case before.State == after.State:
		return ""
	case after.State == "merged", after.State == "closed", before.State == "closed" && after.State == "open":
		return ledger.PRLine(stateMark(after.State), after.URL)
	}
	return ""
}
