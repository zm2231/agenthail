package claudesurface

import (
	"context"
	"crypto/sha256"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"sync"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/transcript"
)

// A cursor continues while the bytes before Offset still hash to Anchor, not
// while the file keeps its device and inode: macOS renumbers st_dev on reboot.
type claudeCompletionCursor struct {
	Offset      int64
	Anchor      string
	SeenAt      time.Time
	Current     claudeTurn
	CompletedID string
}

// owed is whether a replaced transcript's turn is one the cursor has not
// relayed: it ended after every record the cursor read, or it was closing.
func (c claudeCompletionCursor) owed(turn claudeTurn) bool {
	if turn.MessageID == c.CompletedID {
		return false
	}
	if turn.MessageID != "" && turn.MessageID == c.Current.MessageID {
		return true
	}
	seen := c.SeenAt
	for _, at := range []time.Time{c.Current.StartedAt, c.Current.LastAt, c.Current.TerminalAt} {
		if at.After(seen) {
			seen = at
		}
	}
	return !seen.IsZero() && turn.TerminalAt.After(seen)
}

func (c *Claude) ReadCompletions(ctx context.Context, sess *surface.Session, cursor string) (surface.CompletionBatch, error) {
	path, err := c.sessionTranscript(sess)
	if err != nil {
		return surface.CompletionBatch{}, err
	}
	return c.readCompletions(ctx, sess, path, cursor)
}

// CompletionScan reads each session's completions through one listing of the
// transcripts, taken at its first read.
func (c *Claude) CompletionScan() surface.CompletionReader {
	return &claudeCompletionScan{claude: c}
}

type claudeCompletionScan struct {
	claude      *Claude
	once        sync.Once
	roots       []string
	transcripts func(string) []string
	err         error
}

func (s *claudeCompletionScan) ReadCompletions(ctx context.Context, sess *surface.Session, cursor string) (surface.CompletionBatch, error) {
	s.once.Do(func() {
		if s.roots, s.err = surface.ClaudeConfigRoots(s.claude.home); s.err == nil {
			s.transcripts = s.claude.transcripts.pass(s.roots)
		}
	})
	if s.err != nil {
		return surface.CompletionBatch{}, s.err
	}
	path, err := sessionTranscriptIn(sess, s.roots, s.transcripts)
	if err != nil {
		return surface.CompletionBatch{}, err
	}
	return s.claude.readCompletions(ctx, sess, path, cursor)
}

func (c *Claude) readCompletions(ctx context.Context, sess *surface.Session, path, cursor string) (surface.CompletionBatch, error) {
	var saved claudeCompletionCursor
	resume := false
	if cursor != "" {
		if err := json.Unmarshal([]byte(cursor), &saved); err != nil {
			return surface.CompletionBatch{}, err
		}
		var err error
		if resume, err = cursorHolds(path, saved); err != nil {
			return surface.CompletionBatch{}, err
		}
	}
	checkpoint := saved
	state := &claudeObservationState{}
	if resume {
		state.current, state.hasCurrent = saved.Current, saved.Current.UserID != "" || saved.Current.MessageID != ""
	}
	batch := surface.CompletionBatch{}
	collect := func() {
		if state.hasCompleted && state.completed.MessageID != checkpoint.CompletedID {
			turn := state.completed
			checkpoint.CompletedID = turn.MessageID
			if cursor != "" && !turn.Interrupted && (resume || saved.owed(turn)) {
				batch.Events = append(batch.Events, surface.Completion{ID: turn.MessageID, InputID: turn.UserID, Text: turn.Assistant, User: turn.User, CompletedAt: turn.TerminalAt})
			}
		}
	}
	apply := func(line []byte) error {
		var record claudeRecord
		if json.Unmarshal(line, &record) != nil {
			return nil
		}
		if at, err := time.Parse(time.RFC3339Nano, record.Timestamp); err == nil && at.After(checkpoint.SeenAt) {
			checkpoint.SeenAt = at
		}
		if err := state.apply(line); err != nil {
			return err
		}
		collect()
		return nil
	}
	if resume {
		offset, err := transcript.ScanAppendedJSONL(ctx, path, saved.Offset, maxClaudeTranscriptRecordBytes, apply)
		if err != nil {
			return surface.CompletionBatch{}, err
		}
		checkpoint.Offset = offset
	} else {
		lines, offset, err := transcript.ReadRecentJSONLLines(ctx, path, 0, initialClaudeObservationBytes, maxClaudeTranscriptRecordBytes)
		if err != nil {
			return surface.CompletionBatch{}, err
		}
		for _, line := range lines {
			if err := apply(line); err != nil {
				return surface.CompletionBatch{}, err
			}
		}
		checkpoint.Offset = offset
	}
	if state.hasCurrent && state.current.Closing && c.settledAfter(sess, state.current.TerminalAt) {
		state.settle()
		collect()
	}
	checkpoint.Current = state.current
	anchor, err := completionAnchor(path, checkpoint.Offset)
	if err != nil {
		return surface.CompletionBatch{}, err
	}
	checkpoint.Anchor = anchor
	encoded, err := json.Marshal(checkpoint)
	batch.Cursor = string(encoded)
	return batch, err
}

func cursorHolds(path string, cursor claudeCompletionCursor) (bool, error) {
	info, err := os.Stat(path)
	if err != nil {
		return false, err
	}
	if cursor.Offset < 0 || cursor.Offset > info.Size() {
		return false, nil
	}
	anchor, err := completionAnchor(path, cursor.Offset)
	if err != nil {
		return false, err
	}
	return anchor == cursor.Anchor, nil
}

const transcriptAnchorBytes = 256

func completionAnchor(path string, offset int64) (string, error) {
	tail, err := transcriptTail(path, offset)
	if err != nil {
		return "", err
	}
	return anchorOf(tail), nil
}

func anchorOf(tail []byte) string {
	return fmt.Sprintf("%x", sha256.Sum256(tail))
}

// transcriptTail returns the bytes an anchor at offset covers.
func transcriptTail(path string, offset int64) ([]byte, error) {
	f, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	info, err := f.Stat()
	if err != nil {
		return nil, err
	}
	if offset < 0 || offset > info.Size() {
		return nil, fmt.Errorf("relay transcript was truncated before its saved cursor")
	}
	start := max(int64(0), offset-transcriptAnchorBytes)
	data := make([]byte, offset-start)
	if _, err := io.ReadFull(io.NewSectionReader(f, start, offset-start), data); err != nil {
		return nil, err
	}
	return data, nil
}
