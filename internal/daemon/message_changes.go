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
// Registry reads and event writes happen outside mu, which every
// state.changed takes before a daemon reply goes out; a race between them can
// repeat an announcement but never drop one.
type messageAnnouncer struct {
	mu sync.Mutex
	// ready is false until readMessageBaseline runs.
	ready      bool
	queue      map[string]string
	watermark  string
	deliveries map[string]struct{}
}

type messageState struct {
	queue     map[string]string
	watermark string
	changes   []registry.DeliveryChange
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
// apps already know. The daemon reads it before any front end listens: a
// write it absorbed after an app connected would never be announced.
func (d *Daemon) readMessageBaseline() {
	d.messages.mu.Lock()
	ready := d.messages.ready
	d.messages.mu.Unlock()
	if ready {
		return
	}
	state := d.readMessageState()
	d.messages.mu.Lock()
	defer d.messages.mu.Unlock()
	if !d.messages.ready {
		d.adoptMessageState(state)
		d.messages.ready = true
	}
}

func (d *Daemon) readMessageState() messageState {
	queue, err := d.Registry.QueueMarks()
	if err != nil {
		d.log.Printf("read queued messages: %s", err)
	}
	watermark, err := d.Registry.DeliveryWatermark()
	if err != nil {
		d.log.Printf("read deliveries: %s", err)
	}
	changes, err := d.Registry.DeliveryChangesSince(watermark)
	if err != nil {
		d.log.Printf("read deliveries: %s", err)
	}
	return messageState{queue: queue, watermark: watermark, changes: changes}
}

func (d *Daemon) adoptMessageState(state messageState) {
	if state.queue == nil {
		state.queue = map[string]string{}
	}
	d.messages.queue, d.messages.watermark, d.messages.deliveries = state.queue, state.watermark, map[string]struct{}{}
	d.knowDeliveries(state.changes)
}

func (d *Daemon) announceMessageChanges() {
	d.messages.mu.Lock()
	watermark := d.messages.watermark
	d.messages.mu.Unlock()
	marks, marksErr := d.Registry.QueueMarks()
	if marksErr != nil {
		d.log.Printf("read queued messages: %s", marksErr)
	}
	changes, changesErr := d.Registry.DeliveryChangesSince(watermark)
	if changesErr != nil {
		d.log.Printf("read deliveries: %s", changesErr)
	}
	var queued, delivered []string
	d.messages.mu.Lock()
	if marksErr == nil {
		for sessionID, mark := range marks {
			if previous, ok := d.messages.queue[sessionID]; !ok || previous != mark {
				queued = append(queued, sessionID)
			}
		}
		for sessionID := range d.messages.queue {
			if _, ok := marks[sessionID]; !ok {
				queued = append(queued, sessionID)
			}
		}
		d.messages.queue = marks
	}
	if changesErr == nil {
		told := map[string]bool{}
		for _, change := range changes {
			if _, known := d.messages.deliveries[change.Signature]; known || told[change.TargetSessionID] {
				continue
			}
			told[change.TargetSessionID] = true
			delivered = append(delivered, change.TargetSessionID)
		}
		d.knowDeliveries(changes)
	}
	d.messages.mu.Unlock()
	for _, sessionID := range queued {
		d.publishRawEvent("state.changed", sessionID, map[string]string{"source": "queue"})
	}
	for _, sessionID := range delivered {
		d.publishRawEvent("state.changed", sessionID, map[string]string{"source": "delivery"})
	}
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
	ready, watermark := d.messages.ready, d.messages.watermark
	d.messages.mu.Unlock()
	if !ready {
		return
	}
	if sessionID == "" {
		state := d.readMessageState()
		d.messages.mu.Lock()
		d.adoptMessageState(state)
		d.messages.mu.Unlock()
		return
	}
	mark, markErr := d.Registry.QueueMark(sessionID)
	changes, changesErr := d.Registry.SessionDeliveryChangesSince(watermark, sessionID)
	d.messages.mu.Lock()
	defer d.messages.mu.Unlock()
	if markErr == nil {
		if mark == "" {
			delete(d.messages.queue, sessionID)
		} else {
			d.messages.queue[sessionID] = mark
		}
	}
	if changesErr == nil {
		for _, change := range changes {
			d.messages.deliveries[change.Signature] = struct{}{}
		}
	}
}
