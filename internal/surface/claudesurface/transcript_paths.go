package claudesurface

import (
	"context"
	"fmt"
	"path/filepath"
	"slices"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/transcript"
)

// conversationRoot returns the config root that holds a conversation's
// session records and transcripts, or "" when no root holds it yet. A
// conversation found in two roots is refused rather than guessed.
//
// Claude rewrites its record in place, which leaves it empty for a moment. A
// live record that does not decode in a root other than the holding one may
// be a second holder, or the only one, so the root is read again until that
// record reads.
func (c *Claude) conversationRoot(ctx context.Context, conversationID string) (string, error) {
	read := c.scanRecords(ctx)
	deadline := time.Now().Add(claudeRecordRereadWait)
	for {
		if read.err != nil {
			return "", read.err
		}
		root, err := read.holdingRoot(conversationID)
		if err != nil {
			return "", err
		}
		unknown := read.unknownHolders(root)
		if len(unknown) == 0 {
			return root, nil
		}
		if !time.Now().Before(deadline) {
			first := unknown[0]
			return "", surface.DeliveryUnavailable(fmt.Errorf("Claude process %d runs but its session record %s cannot be read, so Agenthail cannot tell whether it holds conversation %s in %s", first.pid, first.path, conversationID, first.root))
		}
		select {
		case <-ctx.Done():
			return "", ctx.Err()
		case <-time.After(claudeRecordRereadEvery):
		}
		read = c.readRecordsAndTranscripts()
	}
}

// knownRoot is the root a conversation is known to be in now, for a reader
// that falls back to a default root and so does not wait out a record that
// does not read.
func (c *Claude) knownRoot(conversationID string) string {
	root, _ := c.readRecordsAndTranscripts().holdingRoot(conversationID)
	return root
}

var (
	claudeRecordRereadEvery = 10 * time.Millisecond
	claudeRecordRereadWait  = time.Second
)

func (read claudeRecordsRead) holdingRoot(conversationID string) (string, error) {
	found := map[string]bool{}
	for _, record := range read.records {
		if transcript.String(record.fields, "sessionId") == conversationID {
			found[record.root] = true
		}
	}
	return claudeHoldingRoot(conversationID, read.roots, found, read.transcripts(conversationID))
}

func (read claudeRecordsRead) unknownHolders(root string) []unreadableRecord {
	var out []unreadableRecord
	for _, record := range read.unreadable {
		if record.root != root {
			out = append(out, record)
		}
	}
	return out
}

func claudeHoldingRoot(conversationID string, roots []string, found map[string]bool, transcripts []string) (string, error) {
	for _, path := range transcripts {
		found[claudeTranscriptRoot(path)] = true
	}
	var holding []string
	for _, root := range roots {
		if found[root] {
			holding = append(holding, root)
		}
	}
	if len(holding) > 1 {
		return "", surface.DeliveryTerminal(fmt.Errorf("Claude conversation %s exists in more than one Claude config directory (%s); remove it from all but one", conversationID, strings.Join(holding, ", ")), surface.DeliveryInvalidRequest)
	}
	if len(holding) == 0 {
		return "", nil
	}
	return holding[0], nil
}

func claudeTranscriptRoot(path string) string {
	return filepath.Dir(filepath.Dir(filepath.Dir(path)))
}

// sessionTranscript returns the transcript a read of sess uses, refusing a
// conversation whose transcripts lie in more than one config root.
func (c *Claude) sessionTranscript(sess *surface.Session) (string, error) {
	roots, err := surface.ClaudeConfigRoots(c.home)
	if err != nil {
		return "", err
	}
	return sessionTranscriptIn(sess, roots, c.transcripts.pass(roots))
}

func sessionTranscriptIn(sess *surface.Session, roots []string, transcripts func(string) []string) (string, error) {
	paths := transcripts(sess.ID)
	if _, err := claudeHoldingRoot(sess.ID, roots, map[string]bool{}, paths); err != nil {
		return "", err
	}
	if sess.Transcript != "" {
		return sess.Transcript, nil
	}
	return onlyTranscript(paths), nil
}

// claudeRootTranscript returns a conversation's one transcript when it lies
// under root.
func claudeRootTranscript(paths []string, root string) string {
	path := onlyTranscript(paths)
	if path == "" || claudeTranscriptRoot(path) != root {
		return ""
	}
	return path
}

// awaitHostTranscript waits for a hosted session's first transcript write.
// Claude creates the file when the first turn starts, in a project folder it
// names itself. Each tick checks the folder Claude usually picks for the
// session's working directory, which costs a stat per config root; a lookup
// across every project folder, which costs a directory listing of each, runs
// when that file appears and every few seconds otherwise, so a transcript in
// a folder named some other way is still found.
func (c *Claude) awaitHostTranscript(ctx context.Context, sess *surface.Session, timeout time.Duration) (string, error) {
	roots, err := surface.ClaudeConfigRoots(c.home)
	if err != nil {
		return "", err
	}
	var likely []string
	if sess.Cwd != "" && surface.SafeFileName(sess.ID) {
		for _, root := range roots {
			likely = append(likely, filepath.Join(root, "projects", claudeProjectDirName(sess.Cwd), sess.ID+".jsonl"))
		}
	}
	deadline := time.NewTimer(timeout)
	defer deadline.Stop()
	tick := time.NewTicker(claudeHostTranscriptTick)
	defer tick.Stop()
	probe := *sess
	probe.Transcript = ""
	for ticks := 0; ; ticks++ {
		if ticks%claudeHostTranscriptLookupTicks == 0 || slices.ContainsFunc(likely, transcript.FileExists) {
			path, err := c.sessionTranscript(&probe)
			if err != nil {
				return "", err
			}
			if path != "" && transcript.FileExists(path) {
				return path, nil
			}
		}
		select {
		case <-ctx.Done():
			return "", ctx.Err()
		case <-deadline.C:
			return "", surface.ErrStreamWindow
		case <-tick.C:
		}
	}
}

const claudeHostTranscriptTick = 250 * time.Millisecond

var claudeHostTranscriptLookupTicks = 8

func (c *Claude) TranscriptOnDisk(sess *surface.Session) bool {
	path, err := c.sessionTranscript(sess)
	return err == nil && transcript.FileExists(path)
}
