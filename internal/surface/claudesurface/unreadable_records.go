package claudesurface

import (
	"context"
	"fmt"
	"os"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
)

type unreadableRecord struct {
	pid  int
	path string
	root string
}

// A live process whose record cannot be read may hold any conversation.
func (c *Claude) unreadableRecords() []unreadableRecord {
	return c.readRecords().unreadable
}

// unreadableLive reports whether live process pid wrote the record at path
// that did not decode, rather than an earlier process that held its pid.
func unreadableLive(path string, pid int) bool {
	if pid <= 0 || !claudeProcessAlive(pid) {
		return false
	}
	info, err := os.Stat(path)
	started, startErr := processStartedAt(pid)
	return err == nil && startErr == nil && !info.ModTime().Before(started.Add(-time.Second))
}

func refuseUnknownHolders(conversation string, unreadable []unreadableRecord) error {
	first := unreadable[0]
	return surface.DeliveryUnavailable(fmt.Errorf("%w: Claude process %d runs but its session record %s cannot be read, so it may hold conversation %s; Agenthail does not open a second copy in the Claude host until the record reads", surface.ErrDeliveryHeld, first.pid, first.path, conversation))
}

// awaitReadableRecords holds a move or adoption until a read finds every live
// process's record readable, since an unreadable one may be another holder,
// and returns that read for the decision.
func (c *Claude) awaitReadableRecords(ctx context.Context, conversation string, wait time.Duration) (claudeRecordsRead, error) {
	deadline := time.Now().Add(wait)
	for {
		read := c.readRecords()
		if read.err != nil {
			return claudeRecordsRead{}, read.err
		}
		if len(read.unreadable) == 0 {
			return read, nil
		}
		if !time.Now().Before(deadline) {
			first := read.unreadable[0]
			reason := fmt.Sprintf("Claude process %d may hold it, but its session record %s cannot be read yet", first.pid, first.path)
			return claudeRecordsRead{}, surface.DeliveryTerminal(&surface.AdoptBusyError{Session: conversation, Reason: reason}, surface.DeliveryInvalidRequest)
		}
		select {
		case <-ctx.Done():
			return claudeRecordsRead{}, ctx.Err()
		case <-time.After(claudeAdoptPollEvery):
		}
	}
}

func (c *Claude) UnreadableRecord(pid int) (string, bool) {
	for _, record := range c.unreadableRecords() {
		if record.pid == pid {
			return record.path, true
		}
	}
	return "", false
}
