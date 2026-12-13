package surface

import (
	"context"
	"encoding/json"
	"errors"
	"io"
)

// ErrMoveInRunning is returned when a process here already holds a
// conversation a move brought, so the move can no longer be abandoned.
var ErrMoveInRunning = errors.New("the conversation already runs here")

// ErrMoveInRefused is returned when the runtime here refused to start a
// conversation a move placed, and the placed copy was set aside.
var ErrMoveInRefused = errors.New("the runtime here refused the conversation")

// ErrMoveInPlaced is returned when a move's files may still be where the
// runtime finds them, so the outcome of the move-in is unknown.
var ErrMoveInPlaced = errors.New("the conversation's files may still be in place here")

// A failed root move whose files could not all be put back; recovery settles it.
var ErrRootMoveUnsettled = errors.New("the conversation's files may be split between config roots")

// MoveRefusal is a conversation PrepareMove will not move, for a reason the
// person can act on.
type MoveRefusal struct{ Reason string }

func (e MoveRefusal) Error() string { return e.Reason }

// MoveOut is an idle conversation held for a move to another host. Its
// transcript stays unchanged until Release, which ends the hold.
type MoveOut struct {
	Conversation   string `json:"conversation"`
	Cwd            string `json:"cwd"`
	Title          string `json:"title,omitempty"`
	Model          string `json:"model,omitempty"`
	PermissionMode string `json:"permissionMode,omitempty"`
	Size           int64  `json:"size"`
	SHA256         string `json:"sha256"`
	// PartsSize is the bytes of every other file the move carries.
	PartsSize int64 `json:"partsSize"`
	// State is what the runtime keeps of the conversation outside its
	// files, which the target puts back.
	State json.RawMessage `json:"state,omitempty"`
	// Stopped names the process the hold ended, as an adoption does.
	Stopped                    string          `json:"stopped,omitempty"`
	ProjectSettings            json.RawMessage `json:"projectSettings,omitempty"`
	SettingsWithoutCredentials []string        `json:"settingsWithoutCredentials,omitempty"`
	Release                    func()          `json:"-"`
	// Restart starts the conversation the hold stopped again, after Release,
	// for a move that did not happen. It is nil when the hold stopped
	// nothing.
	Restart func(context.Context) (*Session, error) `json:"-"`
}

// MoveIn is a conversation arriving from another host: where it runs here
// and what its transcript must be.
type MoveIn struct {
	MoveID          string
	Conversation    string
	Cwd             string
	Title           string
	Model           string
	PermissionMode  string
	Size            int64
	SHA256          string
	PartsSize       int64
	State           json.RawMessage
	Root            string
	ProjectSettings json.RawMessage
}

// ProjectSettingsCarrier merges a moving conversation's project settings into
// this machine before it resumes. The undo removes only what the merge added,
// and a repeated merge adds nothing.
type ProjectSettingsCarrier interface {
	CarryProjectSettings(in MoveIn) (func() error, error)
}

// MoveToRoot runs under the hold PrepareMove returned. CheckRoot refuses a
// root no move could reach, before anything is held or stopped.
type RootMover interface {
	CheckRoot(root string) error
	MoveToRoot(ctx context.Context, out *MoveOut, moveID, root string) (*Session, error)
	RecoverRootMove(ctx context.Context, conversation, moveID, root string) (bool, error)
}

// MoveBusyProbe names what a move of sess would have to wait for, such as a
// turn or a background task, read without holding the conversation so a
// waiting move does not get in the way of the work it waits on. Empty means
// the move could start now.
type MoveBusyProbe interface {
	MoveBusy(ctx context.Context, sess *Session) (string, error)
}

// SessionMover moves an idle conversation between machines. The source holds
// it with PrepareMove, takes its files out of the runtime's reach with
// ArchiveMove and streams them with WriteMoveArchive; RestoreMove puts them
// back when the move did not happen. The target checks it can take the
// conversation with CheckMoveIn and takes it with ReceiveMove.
type SessionMover interface {
	// MoveCwd is the working directory PrepareMove would declare, read
	// without stopping or holding anything, so the target can be asked first.
	MoveCwd(ctx context.Context, sess *Session) (string, error)
	PrepareMove(ctx context.Context, sess *Session, request AdoptRequest) (*MoveOut, error)
	ArchiveMove(conversation, moveID string) error
	RestoreMove(conversation, moveID string) error
	WriteMoveArchive(w io.Writer, conversation, moveID string) error
	CheckMoveIn(in MoveIn) error
	// ReceiveMove runs admit while it holds the conversation, before it
	// places anything, so a move that admit finds aborted places nothing. A
	// failed move-in leaves no copy the runtime finds; when it cannot be sure
	// of that its error wraps ErrMoveInRunning or ErrMoveInPlaced.
	ReceiveMove(ctx context.Context, in MoveIn, archive io.Reader, admit func() error) (*Session, error)
	// DropMoveIn holds the conversation, runs admit, sets aside any copy the
	// move placed here and runs commit, so nothing resumes it in between. A
	// conversation a process here holds returns ErrMoveInRunning; an admit
	// error leaves everything in place.
	DropMoveIn(ctx context.Context, conversation, moveID string, admit, commit func() error) error
}
