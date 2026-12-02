package daemon

import (
	"fmt"
	"time"

	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/surface"
)

const (
	workLogQuiet     = time.Hour
	workLogNudgePass = 5 * time.Minute
)

func workLogNudgeKey(sessionID, itemID string) string {
	return "work-log-nudge-" + sessionID + "-" + itemID
}

// Each host nudges only the sessions it runs, from its copy of the ledger.
func (d *Daemon) nudgeQuietHolders(now time.Time) {
	last := d.workLogNudgedAt.Load()
	if last != 0 && now.Sub(time.Unix(0, last)) < workLogNudgePass || !d.workLogNudgedAt.CompareAndSwap(last, now.UnixNano()) {
		return
	}
	store := d.ledgerStore()
	keys, err := store.ProjectsWith(ledger.EventWorkItem)
	if err != nil {
		d.log.Printf("work log nudge: %s", err)
		return
	}
	for _, key := range keys {
		board, err := store.Board(key)
		if err != nil {
			d.log.Printf("work log nudge in %s: %s", key, err)
			continue
		}
		for _, item := range board.WorkItems() {
			if item.State != ledger.WorkInProgress || item.Assignee == "" {
				continue
			}
			quiet := now.Sub(item.LastHolderActivity())
			if quiet < workLogQuiet || !d.runsHereBusy(item.Assignee) {
				continue
			}
			message := fmt.Sprintf("[agenthail] You hold %s and have not logged to it for %s.\n%s", ledger.ShortID(item.ID), quiet.Truncate(time.Minute), ledger.HolderGuidance(item.ID, d.usesMCP(item.Assignee)))
			if _, err := d.sendNotice(noticeRecipient{sessionID: item.Assignee, role: "holder"}, message, workLogNudgeKey(item.Assignee, item.ID)); err != nil {
				d.log.Printf("work log nudge to %s for %s: %s", d.resolveDisplay(item.Assignee), item.ID, err)
			}
		}
	}
}

func (d *Daemon) runsHereBusy(sessionID string) bool {
	if host, err := d.Registry.SessionHost(sessionID); err != nil || host != "" {
		return false
	}
	session, err := d.Registry.Session(sessionID)
	return err == nil && session.Status == surface.StatusBusy
}
