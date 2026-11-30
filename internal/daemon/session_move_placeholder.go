package daemon

import (
	"context"
	"encoding/json"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

// confirmMovedRow removes the placeholder a completed move left once the
// target answers that it no longer lists the session, as a reconcile with
// the target would. The target lists it from taking the move, under the
// source's row until its own replaces it, so only the target's discovery
// dropping it ends the placeholder. While the target does not answer, or
// answers without saying, the placeholder stays with the target's other rows.
func (d *Daemon) confirmMovedRow(ctx context.Context, host *pairedHost, moveID, conversation string) {
	patience := d.movedRowPatience
	if patience == 0 {
		patience = 2 * catalogDiscoveryInterval
	}
	for {
		select {
		case <-ctx.Done():
			return
		case <-time.After(patience):
		}
		if !d.holdsMovedPlaceholder(host, conversation) {
			return
		}
		status, err := d.moveStatusOnHost(ctx, host, moveID)
		if err != nil || status.State == registry.MoveResumed && (status.Listed == nil || *status.Listed) {
			continue
		}
		if err := d.removeHostRow(host.record.ID, conversation, "omitted_by_host"); err != nil {
			d.logRuntimeError("move "+moveID+" placeholder", err)
		}
		return
	}
}

func (d *Daemon) holdsMovedPlaceholder(host *pairedHost, conversation string) bool {
	if owner, err := d.Registry.SessionHost(conversation); err != nil || owner != host.record.ID {
		return false
	}
	fingerprint, found, err := d.Registry.CatalogProjectionFingerprint(conversation)
	if err != nil || !found {
		return false
	}
	var row struct {
		CurrentReason string `json:"currentReason"`
	}
	return json.Unmarshal([]byte(fingerprint), &row) == nil && row.CurrentReason == surface.PresenceMoving
}

func (d *Daemon) listsMovedIn(conversation string) bool {
	if owner, err := d.Registry.SessionHost(conversation); err != nil || owner != "" {
		return false
	}
	_, found, err := d.Registry.CatalogProjectionFingerprint(conversation)
	return err == nil && found
}
