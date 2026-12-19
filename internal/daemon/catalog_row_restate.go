package daemon

import (
	"encoding/json"
	"errors"

	"github.com/zm2231/agenthail/internal/registry"
)

const catalogRowRestateBatch = 256

// restateChangedRows brings the stored projection of each row a presentation
// input changed up to date with what the snapshot shows of it. Discovery
// rewrites only the rows it lists, and the presence pass only a row's
// presence, so without this an archived, ended or retired row's pin, snooze,
// name, worktree or pull requests reached the snapshot but never the stream.
// It reads only the queued rows, so a pass with nothing queued costs one read.
func (d *Daemon) restateChangedRows() {
	for {
		changes, err := d.Registry.CatalogRowChanges(catalogRowRestateBatch)
		if err != nil {
			d.log.Printf("catalog rows to restate: %s", err)
			return
		}
		if len(changes) == 0 {
			return
		}
		view, err := d.loadCatalogViewState()
		if err != nil {
			d.log.Printf("catalog view state: %s", err)
			return
		}
		ids := make([]string, len(changes))
		for i, change := range changes {
			ids[i] = change.SessionID
		}
		rows := newCatalogRowSourceOf(ids)
		cleared := 0
		for _, change := range changes {
			if !d.restateRow(change.SessionID, rows, view) {
				continue
			}
			if err := d.Registry.ClearCatalogRowChange(change.Seq); err != nil {
				d.log.Printf("catalog row restated %s: %s", d.resolveDisplay(change.SessionID), err)
				return
			}
			cleared++
		}
		if err := d.catalog.flushCommitted(); err != nil {
			d.log.Printf("publish committed catalog events: %s", err)
		}
		if cleared == 0 || len(changes) < catalogRowRestateBatch {
			return
		}
	}
}

// restateRow rewrites one row from its stored projection under the session's
// lock, the lock every pass writes a row under. It reports whether the row is
// settled, so a row another writer changed meanwhile stays queued.
func (d *Daemon) restateRow(sessionID string, rows *catalogRowSource, view catalogViewState) bool {
	defer d.lockWaiting(sessionID)()
	stored, err := d.Registry.CatalogRowStored(sessionID)
	if err != nil {
		d.log.Printf("catalog row of %s: %s", d.resolveDisplay(sessionID), err)
		return false
	}
	if !stored.Found {
		return true
	}
	var row dashboardSession
	if json.Unmarshal([]byte(stored.Fingerprint), &row) != nil {
		return true
	}
	meta, err := rows.row(d.Registry, sessionID)
	if err != nil {
		d.log.Printf("catalog row of %s: %s", d.resolveDisplay(sessionID), err)
		return false
	}
	row.Name, row.Alias = stored.Name, stored.Alias
	row.StartedBy, row.Task, row.Move, row.Worktree, row.PRs = meta.StartedBy, meta.Task, moveRow(meta.Move), nil, nil
	row.Launches = newLaunchViews(meta.Launches)
	if meta.HasWork {
		row.Worktree = newWorkView(meta.Work)
	}
	if len(meta.PRs) > 0 {
		row.PRs = d.prs.Views(meta.PRs)
	}
	for attempt := 0; attempt < 3; attempt++ {
		applyCatalogViewTurn(&row, view, meta.Turn)
		fingerprint, err := json.Marshal(row)
		if err != nil || registry.SameProjection(string(fingerprint), stored.Fingerprint) {
			return err == nil
		}
		written, err := d.catalog.rewriteProjection(sessionID, stored.Fingerprint, string(fingerprint))
		var conflict *registry.CatalogQueueProjectionConflict
		if !errors.As(err, &conflict) {
			if err != nil {
				d.log.Printf("catalog row of %s: %s", d.resolveDisplay(sessionID), err)
			}
			return written
		}
		row.QueueCount = conflict.QueueCount
	}
	return false
}
