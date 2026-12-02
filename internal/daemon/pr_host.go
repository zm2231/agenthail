package daemon

import (
	"context"
	"slices"
	"time"

	"github.com/zm2231/agenthail/internal/github"
	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

type prHost struct{ d *Daemon }

func (h prHost) GitHub() github.Client { return h.d.github }

func (h prHost) ChangePRs(write func(*registry.Registry) (bool, error)) (bool, error) {
	return h.d.changePRs(write)
}

func (h prHost) RowsChanged() { h.d.requestCatalogDiscovery() }

func (h prHost) BoardsRead() { h.d.readLedgerBoards(context.Background()) }

func (h prHost) Display(sessionID string) string { return h.d.resolveDisplay(sessionID) }

func (h prHost) SettleWork(sessionID, reason string) { h.d.settleWork(sessionID, reason) }

func (h prHost) Notice(sessionID, message, key string) error {
	_, err := h.d.sendNotice(noticeRecipient{sessionID: sessionID, role: "pull request"}, message, key)
	return err
}

func (h prHost) LatestTimeline(ctx context.Context, session *surface.Session, adapter surface.Surface, timeout time.Duration) ([]surface.TimelineItem, error) {
	read, _, err := h.d.readSessionPage(ctx, session, adapter, 0, 1, timeout, true)
	return read.Items, err
}

func (h prHost) TimelineText(sessionID string, item surface.TimelineItem) string {
	if !item.Truncated || item.BodyRef == "" {
		return item.Text
	}
	body, _, err := h.d.Registry.SessionJournalBody(sessionID, item.BodyRef, 0, sessionJournalRetentionBytes)
	if err != nil {
		return item.Text
	}
	return string(body)
}

func (d *Daemon) changePRs(write func(*registry.Registry) (bool, error)) (bool, error) {
	changed, err := write(d.Registry)
	if err == nil && changed {
		d.requestCatalogDiscovery()
	}
	return changed, err
}

func (h prHost) held(sessionID string) []heldWork {
	d := h.d
	session, err := d.Registry.Session(sessionID)
	if err != nil {
		return nil
	}
	held, err := d.heldWork(*session)
	if err != nil {
		d.log.Printf("held work for %s: %s", d.resolveDisplay(sessionID), err)
		return nil
	}
	return held
}

func (h prHost) OnlyActiveItem(sessionID string) (string, string) {
	var active *heldWork
	held := h.held(sessionID)
	for i := range held {
		if held[i].item.State != ledger.WorkInProgress {
			continue
		}
		if active != nil {
			return "", ""
		}
		active = &held[i]
	}
	if active == nil {
		return "", ""
	}
	return active.key, active.item.ID
}

func (h prHost) LogItem(sessionID, ledgerKey, itemID, line string) {
	if ledgerKey == "" || itemID == "" {
		return
	}
	for _, held := range h.held(sessionID) {
		if held.key == ledgerKey && held.item.ID == itemID && !latestPRLine(held.item, line) {
			h.d.logPRLine(sessionID, ledgerKey, itemID, line)
		}
	}
}

func (d *Daemon) logPRLine(sessionID, ledgerKey, itemID, line string) {
	req := ledger.WorkRequest{ProjectKey: ledgerKey, SessionID: sessionID, Action: ledger.WorkLog, ItemID: itemID, Text: line, LogType: "progress", Source: ledger.WorkSourcePRItem}
	if _, err := d.ledgerStore().Work(req, time.Now()); err != nil {
		d.log.Printf("log %q to %s on %s: %s", line, itemID, ledgerKey, err)
	}
}

// latestPRLine reports whether line repeats the watcher's latest line for its
// pull request on item, so a retried log is dropped but a reopen is not.
func latestPRLine(item ledger.WorkItem, line string) bool {
	_, url, _ := ledger.ParsePRLine(line)
	for _, e := range slices.Backward(item.Timeline) {
		if _, logged, ok := ledger.ParsePRLine(e.Text); ok && logged == url && e.Source == ledger.WorkSourcePRItem {
			return e.Text == line
		}
	}
	return false
}
