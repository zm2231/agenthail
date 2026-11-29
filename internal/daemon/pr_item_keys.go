package daemon

import (
	"fmt"
	"time"

	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/registry"
)

// keyPRItems records the ledger of each linked pull request's work item that
// a build keeping only the item's id left unkeyed. The item is the one with
// that id on a ledger the session reaches; of several, the one the session
// holds; of several held, the one on the pull request's own repository's
// ledger. A pull request that still matches several is untied from its item,
// and each of them says so, with the command that ties it again.
func (d *Daemon) keyPRItems() {
	rows, err := d.Registry.UnkeyedPRItems()
	if err != nil {
		d.log.Printf("pull request items to key: %s", err)
		return
	}
	if len(rows) == 0 {
		return
	}
	var keyed, byRepo, cleared int
	for _, row := range rows {
		candidates, err := d.prItemCandidates(row)
		if err != nil {
			d.log.Printf("key the item of %s for %s: %s", row.URL, d.resolveDisplay(row.SessionID), err)
			continue
		}
		key, repo := pickPRItemLedger(row, candidates)
		switch {
		case key == "":
			cleared++
		case repo:
			byRepo++
		default:
			keyed++
		}
		if err := d.Registry.KeyPRItem(row.SessionID, row.Repo, row.Number, key); err != nil {
			d.log.Printf("key the item of %s for %s: %s", row.URL, d.resolveDisplay(row.SessionID), err)
			continue
		}
		if key == "" {
			for _, c := range candidates {
				d.tellPRItemCleared(row, c)
			}
		}
	}
	if err := d.Registry.ClearUnkeyedPRItems(); err != nil {
		d.log.Printf("pull request items to key: %s", err)
	}
	d.requestCatalogDiscovery()
	d.log.Printf("pull request work items keyed to their ledger: %d by the only match, %d by repository, %d untied as ambiguous", keyed, byRepo, cleared)
}

type prItemCandidate struct {
	key  string
	item ledger.WorkItem
}

func (d *Daemon) prItemCandidates(row registry.SessionPR) ([]prItemCandidate, error) {
	session, err := d.Registry.Session(row.SessionID)
	if err != nil {
		return nil, nil
	}
	store := d.ledgerStore()
	targets, _, err := d.ledgerTargets(store, *session)
	if err != nil {
		return nil, err
	}
	var found []prItemCandidate
	for _, target := range targets {
		board, err := store.Board(target.key)
		if err != nil {
			return nil, err
		}
		if item, ok := board.WorkItem(row.ItemID); ok {
			found = append(found, prItemCandidate{key: target.key, item: item})
		}
	}
	return found, nil
}

// pickPRItemLedger is the ledger key of the one candidate the pull request is
// for, and whether its repository told it apart; empty when none or several.
func pickPRItemLedger(row registry.SessionPR, candidates []prItemCandidate) (string, bool) {
	if len(candidates) == 1 {
		return candidates[0].key, false
	}
	var held []prItemCandidate
	for _, c := range candidates {
		if c.item.Assignee == row.SessionID && c.item.Held() {
			held = append(held, c)
		}
	}
	if len(held) == 1 {
		return held[0].key, false
	}
	for _, c := range held {
		if c.key == "repo:"+row.Repo {
			return c.key, true
		}
	}
	return "", false
}

func (d *Daemon) tellPRItemCleared(row registry.SessionPR, c prItemCandidate) {
	if c.item.Assignee != row.SessionID || !c.item.Held() {
		return
	}
	if !latestPRLine(c.item, ledger.PRLine(ledger.PRUnlinked, row.URL)) {
		d.logPRLine(row.SessionID, c.key, c.item.ID, ledger.PRLine(ledger.PRUnlinked, row.URL))
	}
	text := fmt.Sprintf("Agenthail no longer logs %s here: this session holds a work item %s on more than one ledger and could not tell which one it is for. If it is this one, run: agenthail pr link %s --item %s --project %s --session %s",
		row.URL, c.item.ID, row.URL, c.item.ID, c.key, row.SessionID)
	req := ledger.WorkRequest{ProjectKey: c.key, SessionID: row.SessionID, Action: ledger.WorkLog, ItemID: c.item.ID, Text: text, LogType: "blocker"}
	if _, err := d.ledgerStore().Work(req, time.Now()); err != nil {
		d.log.Printf("tell %s on %s its pull request was untied: %s", c.item.ID, c.key, err)
	}
}
