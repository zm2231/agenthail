package daemon

import (
	"context"

	"github.com/zm2231/agenthail/internal/registry"
)

// followQueueChanges announces queue rows another process wrote, such as a
// CLI queue or a send held for a busy session. The signal names no session,
// so each wake compares every session's queue with the last one announced.
// It follows and reads that baseline before it returns, so a write after it
// returns is announced; the returned loop runs until ctx ends.
func (d *Daemon) followQueueChanges(ctx context.Context) func() {
	wake, release := d.followRegistryChange(registry.ChangeQueue, "queued messages, listing one")
	announced, err := d.Registry.QueueMarks()
	if err != nil {
		d.log.Printf("read queued messages: %s", err)
	}
	return func() {
		defer release()
		for {
			select {
			case <-ctx.Done():
				return
			case <-wake:
				announced = d.announceQueueChanges(announced)
			}
		}
	}
}

func (d *Daemon) announceQueueChanges(announced map[string]string) map[string]string {
	marks, err := d.Registry.QueueMarks()
	if err != nil {
		d.log.Printf("read queued messages: %s", err)
		return announced
	}
	for sessionID, mark := range marks {
		if previous, ok := announced[sessionID]; !ok || previous != mark {
			d.publishEvent("state.changed", sessionID, map[string]string{"source": "queue"})
		}
	}
	for sessionID := range announced {
		if _, ok := marks[sessionID]; !ok {
			d.publishEvent("state.changed", sessionID, map[string]string{"source": "queue"})
		}
	}
	return marks
}
