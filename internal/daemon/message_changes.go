package daemon

import (
	"context"
	"sync"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
)

const messageAnnounceInterval = time.Second

// messageAnnouncer is what open apps were last told about each session's
// queued messages and deliveries. The follower announces a change nothing
// else announced; any state.changed the daemon publishes for a session first
// records that session as announced, since apps reread everything on it.
type messageAnnouncer struct {
	mu sync.Mutex
	// ready is false until readMessageBaseline runs.
	ready      bool
	queue      map[string]string
	watermark  string
	deliveries map[string]struct{}
}

// followMessageChanges announces queued messages and deliveries any process
// wrote: a CLI queue, a send held for a busy session, a delivery a turn took
// up, a hold that expired. The signal names no session, so each wake
// compares every session's queue, and every delivery written since the last
// pass, with what was announced; a write that touches no signal is announced
// on the next tick. Every write after readMessageBaseline is announced; the
// returned loop runs until ctx ends.
func (d *Daemon) followMessageChanges(ctx context.Context) func() {
	wake, release := d.followRegistryChange(registry.ChangeMessages, "queued messages and deliveries, listing one")
	d.readMessageBaseline()
	return func() {
		defer release()
		ticker := time.NewTicker(messageAnnounceInterval)
		defer ticker.Stop()
		for {
			select {
			case <-ctx.Done():
				return
			case <-wake:
			case <-ticker.C:
			}
			d.announceMessageChanges()
		}
	}
}

// readMessageBaseline reads, once, the queued messages and deliveries open
// apps already know. The daemon reads it before any front end listens: it
// opens the follower reader under the lock every state.changed takes first,
// so a request answered meanwhile would wait for both.
func (d *Daemon) readMessageBaseline() {
	d.messages.mu.Lock()
	defer d.messages.mu.Unlock()
	if !d.messages.ready {
		d.messageBaseline()
	}
}

func (d *Daemon) messageBaseline() {
	queue, err := d.Registry.QueueMarks()
	if err != nil {
		d.log.Printf("read queued messages: %s", err)
	}
	watermark, err := d.Registry.DeliveryWatermark()
	if err != nil {
		d.log.Printf("read deliveries: %s", err)
	}
	d.messages.queue, d.messages.watermark, d.messages.deliveries = queue, watermark, map[string]struct{}{}
	if changes, err := d.Registry.DeliveryChangesSince(watermark, ""); err == nil {
		d.knowDeliveries(changes)
	}
	d.messages.ready = true
}

func (d *Daemon) announceMessageChanges() {
	d.messages.mu.Lock()
	defer d.messages.mu.Unlock()
	if marks, err := d.Registry.QueueMarks(); err != nil {
		d.log.Printf("read queued messages: %s", err)
	} else {
		for sessionID, mark := range marks {
			if previous, ok := d.messages.queue[sessionID]; !ok || previous != mark {
				d.publishRawEvent("state.changed", sessionID, map[string]string{"source": "queue"})
			}
		}
		for sessionID := range d.messages.queue {
			if _, ok := marks[sessionID]; !ok {
				d.publishRawEvent("state.changed", sessionID, map[string]string{"source": "queue"})
			}
		}
		d.messages.queue = marks
	}
	changes, err := d.Registry.DeliveryChangesSince(d.messages.watermark, "")
	if err != nil {
		d.log.Printf("read deliveries: %s", err)
		return
	}
	told := map[string]bool{}
	for _, change := range changes {
		if _, known := d.messages.deliveries[change.Signature]; known || told[change.TargetSessionID] {
			continue
		}
		told[change.TargetSessionID] = true
		d.publishRawEvent("state.changed", change.TargetSessionID, map[string]string{"source": "delivery"})
	}
	d.knowDeliveries(changes)
}

// knowDeliveries records changes as announced and moves the watermark to the
// latest of them, keeping only the signatures written at it, the ones the
// next pass reads again.
func (d *Daemon) knowDeliveries(changes []registry.DeliveryChange) {
	latest := d.messages.watermark
	for _, change := range changes {
		latest = max(latest, change.UpdatedAt)
	}
	if latest != d.messages.watermark {
		d.messages.watermark, d.messages.deliveries = latest, map[string]struct{}{}
	}
	for _, change := range changes {
		if change.UpdatedAt == latest {
			d.messages.deliveries[change.Signature] = struct{}{}
		}
	}
}

// coverStateChanged records a session's queued messages and deliveries, or
// every session's for an empty id, as announced by a state.changed about to
// be published. It reads them before that publish, so a write it records was
// committed before the event that tells apps about it.
func (d *Daemon) coverStateChanged(sessionID string) {
	if d.Registry == nil {
		return
	}
	d.messages.mu.Lock()
	defer d.messages.mu.Unlock()
	if !d.messages.ready {
		return
	}
	if sessionID == "" {
		d.messageBaseline()
		return
	}
	if mark, err := d.Registry.QueueMark(sessionID); err == nil {
		if mark == "" {
			delete(d.messages.queue, sessionID)
		} else {
			d.messages.queue[sessionID] = mark
		}
	}
	changes, err := d.Registry.DeliveryChangesSince(d.messages.watermark, sessionID)
	if err != nil {
		return
	}
	for _, change := range changes {
		d.messages.deliveries[change.Signature] = struct{}{}
	}
}
