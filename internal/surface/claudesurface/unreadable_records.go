package claudesurface

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"strconv"
	"strings"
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
	roots, err := surface.ClaudeConfigRoots(c.home)
	if err != nil {
		return nil
	}
	var out []unreadableRecord
	for _, root := range roots {
		dir := filepath.Join(root, "sessions")
		entries, _ := os.ReadDir(dir)
		for _, entry := range entries {
			name, ok := strings.CutSuffix(entry.Name(), ".json")
			pid, err := strconv.Atoi(name)
			if !ok || err != nil || pid <= 0 || !claudeProcessAlive(pid) {
				continue
			}
			path := filepath.Join(dir, entry.Name())
			raw, err := os.ReadFile(path)
			var record map[string]any
			if err != nil || surface.DecodeClaudeSessionRecord(path, raw, &record) == nil {
				continue
			}
			if unreadableLive(path, pid) {
				out = append(out, unreadableRecord{pid: pid, path: path, root: root})
			}
		}
	}
	return out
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

// awaitReadableRecords holds a move or adoption until every live process record reads, since an unreadable one may be another holder.
func (c *Claude) awaitReadableRecords(ctx context.Context, conversation string, wait time.Duration) error {
	deadline := time.Now().Add(wait)
	for {
		unreadable := c.unreadableRecords()
		if len(unreadable) == 0 {
			return nil
		}
		if !time.Now().Before(deadline) {
			first := unreadable[0]
			reason := fmt.Sprintf("Claude process %d may hold it, but its session record %s cannot be read yet", first.pid, first.path)
			return surface.DeliveryTerminal(&surface.AdoptBusyError{Session: conversation, Reason: reason}, surface.DeliveryInvalidRequest)
		}
		select {
		case <-ctx.Done():
			return ctx.Err()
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
