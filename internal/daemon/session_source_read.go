package daemon

import (
	"context"
	"errors"
	"os"

	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/transcript"
)

var errSessionSourceBehind = errors.New("the session source has not read its transcript to the end yet")

func (s *sessionSource) noteTranscriptRead(read surface.TranscriptRead) {
	s.mu.Lock()
	s.transcriptRead = read
	moved := s.readMoved
	s.readMoved = nil
	s.mu.Unlock()
	if moved != nil {
		close(moved)
	}
}

func (s *sessionSource) noteSeededRead() {
	if s.session.Transcript != "" && s.session.TranscriptOffsetSet && s.session.TranscriptIdentity != "" {
		s.noteTranscriptRead(surface.TranscriptRead{Path: s.session.Transcript, Identity: s.session.TranscriptIdentity, Offset: s.session.TranscriptOffset})
	}
}

// readReaches waits until the source has read its transcript as far as the
// transcript stood when it was called, or when the source moved to another
// transcript, and reports whether it got there before ctx ended. A source
// that has said nothing of its transcript, or whose transcript can't be
// found, has nothing to compare and counts as there.
func (s *sessionSource) readReaches(ctx context.Context) bool {
	targetPath, target, targetIdentity := "", int64(0), ""
	for {
		s.mu.Lock()
		read := s.transcriptRead
		if s.readMoved == nil {
			s.readMoved = make(chan struct{})
		}
		moved := s.readMoved
		s.mu.Unlock()
		if read.Path == "" {
			return true
		}
		if read.Path != targetPath {
			info, err := os.Stat(read.Path)
			if err != nil {
				return true
			}
			targetPath, target, targetIdentity = read.Path, info.Size(), transcript.FileIdentity(info)
		}
		if read.Identity == targetIdentity && read.Offset >= target {
			return true
		}
		select {
		case <-moved:
		case <-ctx.Done():
			return false
		}
	}
}
