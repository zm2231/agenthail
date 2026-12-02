package voice

import (
	"bufio"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"time"
)

// A call's log holds every event the call recorded, in order, so a client can
// read a long call from its first line. The files hold the person's spoken
// words, so only the daemon's user can read them.
const (
	callLogCap      = 8 << 20
	callLogsKept    = 20
	callLogMaxAge   = 14 * 24 * time.Hour
	callLogPageMost = 500
	callLogTruncate = "voice/log/truncated"
	callLogGap      = "voice/log/gap"
	callLogStarted  = "voice/call/started"
)

// LogEntry is one event of a call's log; Seq counts from 1 within the call.
type LogEntry struct {
	Seq   int64 `json:"seq"`
	Event Event `json:"event"`
}

// LogPage is the part of a call's log after a sequence.
type LogPage struct {
	AttemptID string     `json:"attemptId"`
	Entries   []LogEntry `json:"entries"`
	// Last is the newest sequence written to the log.
	Last      int64 `json:"last"`
	Ended     bool  `json:"ended"`
	Truncated bool  `json:"truncated"`
}

// CallSummary names one retained call of the current orchestrator
// conversation.
type CallSummary struct {
	AttemptID string    `json:"attemptId"`
	StartedAt time.Time `json:"startedAt"`
	Ended     bool      `json:"ended"`
}

type callLogHeader struct {
	AttemptID string    `json:"attemptId"`
	SessionID string    `json:"sessionId"`
	StartedAt time.Time `json:"startedAt"`
}

// callLog is the log of the call in progress. The caller holds s.mu.
type callLog struct {
	path      string
	seq       int64
	size      int64
	truncated bool
}

func (s *Service) callsDir() string {
	return filepath.Join(filepath.Dir(s.path), "calls")
}

func callLogName(attemptID string) (string, error) {
	if attemptID == "" || strings.ContainsAny(attemptID, `/\`) || attemptID == "." || attemptID == ".." {
		return "", errors.New("a call log needs a plain attemptId")
	}
	return attemptID + ".jsonl", nil
}

// openCallLog starts the log of a new call and prunes old ones. The caller
// holds s.mu; the files are written after it is released.
func (s *Service) openCallLog(attemptID, sessionID string) {
	name, err := callLogName(attemptID)
	if err != nil {
		s.callLog = nil
		return
	}
	dir := s.callsDir()
	path := filepath.Join(dir, name)
	now := s.clock.now().UTC()
	header, _ := json.Marshal(callLogHeader{AttemptID: attemptID, SessionID: sessionID, StartedAt: now})
	header = append(header, '\n')
	s.callLog = &callLog{path: path, size: int64(len(header))}
	logf := s.logf
	s.logWrites.add(func() {
		err := os.MkdirAll(dir, 0o700)
		if err == nil {
			err = os.Chmod(dir, 0o700)
		}
		if err == nil {
			err = os.WriteFile(path, header, 0o600)
		}
		if err != nil && logf != nil {
			logf("voice: start the call log: %v", err)
		}
		pruneCallLogs(dir, name, sessionID, now)
	})
}

// resumeCallLog continues the log of a call the daemon restarted during, so
// what the call says until it is hung up is still logged.
func (s *Service) resumeCallLog() {
	name, err := callLogName(s.state.State.AttemptID)
	if err != nil || !s.active() {
		return
	}
	path := filepath.Join(s.callsDir(), name)
	f, err := os.Open(path)
	if err != nil {
		return
	}
	defer f.Close()
	l := &callLog{path: path}
	reader := bufio.NewReaderSize(f, 64<<10)
	for {
		line, err := reader.ReadBytes('\n')
		if err != nil {
			if len(line) > 0 {
				_ = os.Truncate(path, l.size)
			}
			break
		}
		l.size += int64(len(line))
		var entry LogEntry
		if json.Unmarshal(line, &entry) == nil && entry.Seq > l.seq {
			l.seq = entry.Seq
			l.truncated = entry.Event.Method == callLogTruncate
		}
	}
	s.callLog = l
	s.state.State.LogSeq = l.seq
}

// recordCallStart names whom the call speaks as before any route move. The
// caller holds s.mu.
func (s *Service) recordCallStart() {
	v := &s.state.State
	params := map[string]any{}
	if v.Target != nil {
		params["targetId"], params["targetName"], params["targetLabel"] = v.Target.ID, v.Target.Name, v.TargetLabel
	}
	s.record(Event{Method: callLogStarted, Params: params})
}

// record appends an event to the call's log. The caller holds s.mu.
func (s *Service) record(e Event) {
	l := s.callLog
	if l == nil || l.truncated {
		return
	}
	line, err := json.Marshal(LogEntry{Seq: l.seq + 1, Event: e})
	if err != nil {
		return
	}
	if l.size+int64(len(line))+1 > callLogCap {
		l.truncated = true
		line, _ = json.Marshal(LogEntry{Seq: l.seq + 1, Event: Event{Method: callLogTruncate, Params: map[string]any{}}})
	}
	l.seq++
	l.size += int64(len(line)) + 1
	s.state.State.LogSeq = l.seq
	path, logf := l.path, s.logf
	line = append(line, '\n')
	s.logWrites.add(func() {
		f, err := os.OpenFile(path, os.O_WRONLY|os.O_APPEND, 0o600)
		if err == nil {
			_, err = f.Write(line)
			err = errors.Join(err, f.Close())
		}
		if err != nil && logf != nil {
			logf("voice: write the call log: %v", err)
		}
	})
}

// pruneCallLogs keeps the newest callLogsKept logs of the conversation, none
// older than callLogMaxAge, and drops logs of other conversations and logs
// that cannot be read. keep is never removed.
func pruneCallLogs(dir, keep, sessionID string, now time.Time) {
	entries, err := os.ReadDir(dir)
	if err != nil {
		return
	}
	type kept struct {
		name    string
		started time.Time
	}
	var mine []kept
	for _, entry := range entries {
		name := entry.Name()
		if name == keep || !strings.HasSuffix(name, ".jsonl") {
			continue
		}
		path := filepath.Join(dir, name)
		header, err := readCallLogHeader(path)
		if err != nil || header.SessionID != sessionID || now.Sub(header.StartedAt) > callLogMaxAge {
			_ = os.Remove(path)
			continue
		}
		mine = append(mine, kept{name, header.StartedAt})
	}
	sort.Slice(mine, func(i, j int) bool { return mine[i].started.After(mine[j].started) })
	for i := callLogsKept - 1; i < len(mine); i++ {
		_ = os.Remove(filepath.Join(dir, mine[i].name))
	}
}

func readCallLogHeader(path string) (callLogHeader, error) {
	f, err := os.Open(path)
	if err != nil {
		return callLogHeader{}, err
	}
	defer f.Close()
	line, err := bufio.NewReaderSize(f, 4096).ReadBytes('\n')
	if err != nil {
		return callLogHeader{}, err
	}
	var header callLogHeader
	if err := json.Unmarshal(line, &header); err != nil || header.AttemptID == "" {
		return callLogHeader{}, errors.New("unreadable call log header")
	}
	return header, nil
}

// Log reads up to limit entries of a call's log after the sequence after.
// Only calls of the current orchestrator conversation can be read.
func (s *Service) Log(attemptID string, after int64, limit int) (LogPage, error) {
	name, err := callLogName(attemptID)
	if err != nil {
		return LogPage{}, err
	}
	if limit <= 0 || limit > callLogPageMost {
		limit = callLogPageMost
	}
	current := s.published.Load()
	if current.state.Session == nil {
		return LogPage{}, fs.ErrNotExist
	}
	path := filepath.Join(s.callsDir(), name)
	f, err := os.Open(path)
	if err != nil {
		return LogPage{}, err
	}
	defer f.Close()
	reader := bufio.NewReaderSize(f, 64<<10)
	first, err := reader.ReadBytes('\n')
	if err != nil {
		return LogPage{}, fmt.Errorf("read the call log: %w", err)
	}
	var header callLogHeader
	if json.Unmarshal(first, &header) != nil || header.AttemptID != attemptID || header.SessionID != current.state.Session.ID {
		return LogPage{}, fs.ErrNotExist
	}
	page := LogPage{AttemptID: attemptID, Entries: []LogEntry{}, Ended: !(current.active && current.state.AttemptID == attemptID)}
	for {
		line, err := reader.ReadBytes('\n')
		if err != nil {
			// A line without its newline is still being written, or was torn.
			break
		}
		var entry LogEntry
		if json.Unmarshal(line, &entry) != nil {
			continue
		}
		page.Last = entry.Seq
		if entry.Event.Method == callLogTruncate {
			page.Truncated = true
		}
		if entry.Seq > after && len(page.Entries) < limit {
			page.Entries = append(page.Entries, entry)
		}
	}
	return page, nil
}

// Calls lists the retained calls of the current orchestrator conversation,
// newest first.
func (s *Service) Calls() ([]CallSummary, error) {
	current := s.published.Load()
	calls := []CallSummary{}
	if current.state.Session == nil {
		return calls, nil
	}
	entries, err := os.ReadDir(s.callsDir())
	if errors.Is(err, fs.ErrNotExist) {
		return calls, nil
	}
	if err != nil {
		return nil, err
	}
	for _, entry := range entries {
		if !strings.HasSuffix(entry.Name(), ".jsonl") {
			continue
		}
		header, err := readCallLogHeader(filepath.Join(s.callsDir(), entry.Name()))
		if err != nil || header.SessionID != current.state.Session.ID {
			continue
		}
		calls = append(calls, CallSummary{AttemptID: header.AttemptID, StartedAt: header.StartedAt, Ended: !(current.active && current.state.AttemptID == header.AttemptID)})
	}
	sort.Slice(calls, func(i, j int) bool { return calls[i].StartedAt.After(calls[j].StartedAt) })
	return calls, nil
}

// dropCallLogs removes every call log, for a new orchestrator conversation.
func (s *Service) dropCallLogs() {
	dir := s.callsDir()
	s.logWrites.add(func() { _ = os.RemoveAll(dir) })
}
