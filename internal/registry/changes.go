package registry

import (
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"strconv"
	"time"
)

// ChangeReason names a kind of committed write another process may want to
// react to at once rather than on its next timer.
type ChangeReason string

// ChangeHostDeliveries is a send held for a paired host.
const ChangeHostDeliveries ChangeReason = "host-deliveries"

// ChangeMoveIns is a move arriving here that was accepted or settled.
const ChangeMoveIns ChangeReason = "move-ins"

// ChangeAgentInbox is a message stored in an agent identity's inbox.
const ChangeAgentInbox ChangeReason = "agent-inbox"

// ChangeAliases is a name given to or taken from a session.
const ChangeAliases ChangeReason = "aliases"

// ChangeMessages is a message added to or taken from a session's queue, or a
// delivery that was sent or settled, by any process, so open apps show it
// without waiting for another change. The common writes touch it; the
// follower's timer catches the rest.
const ChangeMessages ChangeReason = "messages"

// ChangeSessions is a session that became local or was unarchived, by any
// process, so the catalog lists it without waiting for its next pass.
const ChangeSessions ChangeReason = "sessions"

// ChangeTurns is a turn a session opened, which the hook of the agent's own
// process, a delivery or the daemon seeing the session run records, so the
// catalog drops the wait the session's row shows and its hearer's notices.
const ChangeTurns ChangeReason = "turns"

// ChangeSignal returns the file that writes for reason touch after they
// commit, creating it so a watcher can follow it before the first write. A
// touch is only a hint: a follower still keeps its timer for any it misses.
func (r *Registry) ChangeSignal(reason ChangeReason) (string, error) {
	path := r.changeSignalPath(reason)
	if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
		return "", err
	}
	file, err := os.OpenFile(path, os.O_CREATE|os.O_WRONLY, 0o600)
	if err != nil {
		return "", err
	}
	return path, file.Close()
}

func (r *Registry) changeSignalPath(reason ChangeReason) string {
	return filepath.Join(filepath.Dir(r.path), "changes", string(reason))
}

// signalChange touches reason's signal file. It never fails the write that
// called it.
func (r *Registry) signalChange(reason ChangeReason) {
	path := r.changeSignalPath(reason)
	stamp := []byte(strconv.FormatInt(time.Now().UnixNano(), 10) + "\n")
	if err := os.WriteFile(path, stamp, 0o600); errors.Is(err, fs.ErrNotExist) && os.MkdirAll(filepath.Dir(path), 0o700) == nil {
		_ = os.WriteFile(path, stamp, 0o600)
	}
}
