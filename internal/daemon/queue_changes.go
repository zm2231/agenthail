package daemon

import (
	"context"
	"sync"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
)

const queueAnnounceInterval = time.Second

// queueAnnounced is each session's queue as last announced, shared by the
// follower and the daemon's own drains so one change is announced once.
type queueAnnounced struct {
	mu    sync.Mutex
	marks map[string]string
}

// followQueueChanges announces queue rows any process wrote, such as a CLI
// queue or a send held for a busy session. The signal names no session, so
// each wake compares every session's queue with the last one announced; a
// write that touches no signal is announced on the next tick. It follows and
// reads that baseline before it returns, so every later write is announced;
// the returned loop runs until ctx ends.
func (d *Daemon) followQueueChanges(ctx context.Context) func() {
	wake, release := d.followRegistryChange(registry.ChangeQueue, "queued messages, listing one")
	marks, err := d.Registry.QueueMarks()
	if err != nil {
		d.log.Printf("read queued messages: %s", err)
	}
	d.queueAnnounced.mu.Lock()
	d.queueAnnounced.marks = marks
	d.queueAnnounced.mu.Unlock()
	return func() {
		defer release()
		ticker := time.NewTicker(queueAnnounceInterval)
		defer ticker.Stop()
		for {
			select {
			case <-ctx.Done():
				return
			case <-wake:
			case <-ticker.C:
			}
			d.announceQueueChanges()
		}
	}
}

func (d *Daemon) announceQueueChanges() {
	d.queueAnnounced.mu.Lock()
	defer d.queueAnnounced.mu.Unlock()
	marks, err := d.Registry.QueueMarks()
	if err != nil {
		d.log.Printf("read queued messages: %s", err)
		return
	}
	announced := d.queueAnnounced.marks
	for sessionID, mark := range marks {
		if previous, ok := announced[sessionID]; !ok || previous != mark {
			d.publishQueueChanged(sessionID)
		}
	}
	for sessionID := range announced {
		if _, ok := marks[sessionID]; !ok {
			d.publishQueueChanged(sessionID)
		}
	}
	d.queueAnnounced.marks = marks
}

// announceQueue announces a session's queue the daemon itself changed, unless
// the follower already announced it as it now stands.
func (d *Daemon) announceQueue(sessionID, mark string) {
	d.queueAnnounced.mu.Lock()
	defer d.queueAnnounced.mu.Unlock()
	if d.queueAnnounced.marks != nil && d.queueAnnounced.marks[sessionID] == mark {
		return
	}
	d.publishQueueChanged(sessionID)
	if d.queueAnnounced.marks == nil {
		return
	}
	if mark == "" {
		delete(d.queueAnnounced.marks, sessionID)
	} else {
		d.queueAnnounced.marks[sessionID] = mark
	}
}

func (d *Daemon) publishQueueChanged(sessionID string) {
	d.publishEvent("state.changed", sessionID, map[string]string{"source": "queue"})
}
