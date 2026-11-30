package claudesurface

import (
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"time"

	"github.com/zm2231/agenthail/internal/claudehost"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/transcript"
)

// claudeSessionRecord is a Claude process's session record and the config
// root it was written under.
type claudeSessionRecord struct {
	root   string
	fields map[string]any
	readAt time.Time
}

// claudeScanAge bounds how long one scan reuses a read of Claude's files and
// background jobs, so a slow scan still sees a process that starts during it.
const claudeScanAge = time.Second

type claudeRecordsKey struct{ c *Claude }

type claudeRecordsRead struct {
	roots   []string
	records []claudeSessionRecord
	// unreadable are the live processes whose records did not decode, as
	// while Claude rewrites one in place; any of them may hold any
	// conversation.
	unreadable  []unreadableRecord
	readAt      time.Time
	transcripts func(string) []string
	err         error
}

// scanRecords is records and a transcript lookup over the same roots, read
// once for every session a scan in ctx observes.
func (c *Claude) scanRecords(ctx context.Context) claudeRecordsRead {
	return surface.ScanShared(ctx, claudeRecordsKey{c}, claudeScanAge, c.readRecordsAndTranscripts)
}

func (c *Claude) readRecordsAndTranscripts() claudeRecordsRead {
	read := c.readRecords()
	if read.err == nil {
		read.transcripts = c.transcripts.pass(read.roots)
	}
	return read
}

// records returns the config roots and the session records of Claude
// processes that are alive in any of them, excluding the records Agenthail
// writes for its own peer workers and relays, and those of the processes the
// host starts only to list commands.
func (c *Claude) records() ([]string, []claudeSessionRecord, error) {
	read := c.readRecords()
	return read.roots, read.records, read.err
}

func (c *Claude) readRecords() claudeRecordsRead {
	read := claudeRecordsRead{readAt: time.Now()}
	roots, err := surface.ClaudeConfigRoots(c.home)
	if err != nil {
		read.err = err
		return read
	}
	read.roots = roots
	for _, root := range roots {
		sessionsDir := filepath.Join(root, "sessions")
		entries, err := os.ReadDir(sessionsDir)
		if err != nil {
			if os.IsNotExist(err) {
				continue
			}
			return claudeRecordsRead{readAt: read.readAt, err: fmt.Errorf("read Claude session directory: %w", err)}
		}
		for _, e := range entries {
			name, ok := strings.CutSuffix(e.Name(), ".json")
			if !ok {
				continue
			}
			pid, pidErr := strconv.Atoi(name)
			if pidErr == nil && !claudeProcessAlive(pid) {
				continue
			}
			readAt := time.Now()
			path := filepath.Join(sessionsDir, e.Name())
			raw, err := os.ReadFile(path)
			if err != nil {
				continue
			}
			var m map[string]any
			if surface.DecodeClaudeSessionRecord(path, raw, &m) != nil {
				if pidErr != nil || !unreadableLive(path, pid) {
					continue
				}
				if m, readAt, ok = rereadTornRecord(path); !ok {
					read.unreadable = append(read.unreadable, unreadableRecord{pid: pid, path: path, root: root})
					continue
				}
			}
			if transcript.String(m, "agenthail") != "" || strings.HasPrefix(transcript.String(m, "sessionId"), claudehost.ListingSessionPrefix) {
				continue
			}
			if pid, ok := m["pid"].(float64); ok && pid > 0 && !claudeRecordLive(m) {
				continue
			}
			read.records = append(read.records, claudeSessionRecord{root: root, fields: m, readAt: readAt})
		}
	}
	return read
}

// rereadTornRecord reads a live process's record again until it decodes:
// Claude rewrites its record in place, which leaves it empty or cut short
// for a moment.
func rereadTornRecord(path string) (map[string]any, time.Time, bool) {
	deadline := time.Now().Add(claudeRecordRereadWait)
	for time.Now().Before(deadline) {
		time.Sleep(claudeRecordRereadEvery)
		readAt := time.Now()
		raw, err := os.ReadFile(path)
		var m map[string]any
		if err == nil && surface.DecodeClaudeSessionRecord(path, raw, &m) == nil {
			return m, readAt, true
		}
	}
	return nil, time.Time{}, false
}

var (
	claudeRecordRereadEvery = 10 * time.Millisecond
	claudeRecordRereadWait  = 50 * time.Millisecond
)

// pidRecord reads the session record Claude process pid wrote, from the
// config root that holds it. When records for the pid sit in more than one
// root, the one its live process wrote wins.
func (c *Claude) pidRecord(pid int) (string, map[string]any, bool) {
	roots, err := surface.ClaudeConfigRoots(c.home)
	if err != nil || pid <= 0 {
		return "", nil, false
	}
	paths := surface.ClaudeSessionRecordPaths(roots, strconv.Itoa(pid))
	var firstPath string
	var first map[string]any
	for _, path := range paths {
		raw, err := os.ReadFile(path)
		if err != nil {
			continue
		}
		var record map[string]any
		if surface.DecodeClaudeSessionRecord(path, raw, &record) != nil {
			continue
		}
		if len(paths) == 1 || claudeRecordLive(record) {
			return path, record, true
		}
		if first == nil {
			firstPath, first = path, record
		}
	}
	return firstPath, first, first != nil
}

func (c *Claude) peerRecordPath(pid int) string {
	if path, _, ok := c.pidRecord(pid); ok {
		return path
	}
	return filepath.Join(surface.ClaudeConfigDir(c.home), "sessions", strconv.Itoa(pid)+".json")
}

func claudeProcessAlive(pid int) bool {
	if pid <= 0 {
		return false
	}
	err := syscall.Kill(pid, 0)
	return err == nil || errors.Is(err, syscall.EPERM)
}
