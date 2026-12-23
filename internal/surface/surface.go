package surface

import (
	"context"
	"errors"
	"fmt"
	"path/filepath"
	"strings"
	"time"
)

type SurfaceKind string

const (
	KindClaude SurfaceKind = "claude"
	KindCodex  SurfaceKind = "codex"
	KindNotion SurfaceKind = "notion"
)

type SessionStatus string

const (
	StatusIdle      SessionStatus = "idle"
	StatusBusy      SessionStatus = "busy"
	StatusOffline   SessionStatus = "offline"
	StatusUnknown   SessionStatus = "unknown"
	StatusNotLoaded SessionStatus = "notLoaded"
)

// WaitingKind names what an open turn is waiting for from its user.
type WaitingKind string

const (
	WaitingQuestion WaitingKind = "question"
	WaitingApproval WaitingKind = "approval"
	WaitingInput    WaitingKind = "input"
	// WaitingDialog is a dialog open in the session's own interface, such as
	// a settings panel, which only that interface can settle.
	WaitingDialog WaitingKind = "dialog"
	// WaitingAsk is an ended turn's questions, answered by the person's next message.
	WaitingAsk WaitingKind = "ask"
)

// Waiting marks a busy turn that cannot continue until its user answers. ID
// is stable for one question, so a new ID means a new question. Answerable is
// a question Agenthail holds and can answer; any other is answered where the
// session runs, or not at all if nothing there shows it. Open lists every open request id, oldest (ID) first.
type Waiting struct {
	Kind       WaitingKind `json:"kind"`
	ID         string      `json:"id"`
	Since      time.Time   `json:"since,omitzero"`
	Answerable bool        `json:"answerable"`
	Open       []string    `json:"open,omitempty"`
	// OpenSince is when each open request began, by id, for a wait read
	// from its provider in this process.
	OpenSince map[string]time.Time `json:"-"`
	// Background is a request from work that runs after the session's turn
	// ended, such as a background agent's prompt. The person still answers
	// it, but it holds no turn, so messages to the session are not held
	// behind it.
	Background bool `json:"background,omitempty"`
}

func (w *Waiting) HoldsTurn() bool {
	return w != nil && !w.Background
}

// PeerHold is a peer message a session held under Claude's cross-session
// policy: From is the address it came from, as Claude names it.
type PeerHold struct {
	From string
	At   time.Time
}

// BackgroundTasks is work a session started that runs on after its turn ends:
// shells, subagents and monitors. Running counts only tasks that are activity;
// an ambient task, such as a monitor waiting for events, is listed but does not
// keep the session's work from being done. Since is when the oldest running
// task started. Source is where the tasks were read: the Claude host, the
// runtime's own listing, the transcript, or only the process's own status,
// which names no tasks.
type BackgroundTasks struct {
	Running bool             `json:"running"`
	Tasks   []BackgroundTask `json:"tasks,omitempty"`
	Since   time.Time        `json:"since,omitzero"`
	Source  string           `json:"source"`
}

const (
	BackgroundSourceHost       = "host"
	BackgroundSourceRuntime    = "runtime"
	BackgroundSourceTranscript = "transcript"
	BackgroundSourceStatus     = "status"
)

// BackgroundTask kinds.
const (
	BackgroundShell   = "shell"
	BackgroundAgent   = "agent"
	BackgroundMonitor = "monitor"
)

type BackgroundTask struct {
	ID          string    `json:"id"`
	Kind        string    `json:"kind"`
	Description string    `json:"description,omitempty"`
	ParentID    string    `json:"parentId,omitempty"`
	Ambient     bool      `json:"ambient,omitempty"`
	Since       time.Time `json:"since,omitzero"`
}

// BackgroundRunning reports whether background tasks keep a session's work
// from being done.
func BackgroundRunning(tasks *BackgroundTasks) bool {
	return tasks != nil && tasks.Running
}

// UsageLimit is a session whose last turn a usage limit refused. ResetsAt is
// when the limit lifts, when Claude said.
type UsageLimit struct {
	ResetsAt time.Time `json:"resetsAt,omitzero"`
}

// TurnStop is a session whose last turn ended on a provider error other than
// a usage limit, so it does not continue until something sends it a message.
// Refused marks a turn the provider's safeguards refused; such a conversation
// refuses every later turn too.
type TurnStop struct {
	TurnID  string    `json:"turnId"`
	At      time.Time `json:"at,omitzero"`
	Reason  string    `json:"reason"`
	Refused bool      `json:"refused,omitempty"`
}

// Lifted reports a limit whose reset time has passed.
func (l *UsageLimit) Lifted(now time.Time) bool {
	return l != nil && !l.ResetsAt.IsZero() && !now.Before(l.ResetsAt)
}

// Activity is how a working session's turn is going: when it started, when
// it last wrote anything, and the tool it is running. A published row's
// BusySince leaves out the time the turn waited on the person, so a client's
// elapsed time from it is time worked; TurnStartedAt then keeps when the
// turn began. NoProcess marks a turn
// its transcript leaves open with no Claude process or session record behind
// it. Clients use it to say how long a session has been quiet; it never
// changes the session's status.
type Activity struct {
	BusySince      time.Time    `json:"busySince,omitzero"`
	TurnStartedAt  time.Time    `json:"turnStartedAt,omitzero"`
	LastProgressAt time.Time    `json:"lastProgressAt,omitzero"`
	Tool           *RunningTool `json:"tool,omitempty"`
	NoProcess      bool         `json:"noProcess,omitempty"`
	// Claude stays busy after its reply while Stop hooks run.
	FinishingSince time.Time `json:"finishingSince,omitzero"`
	EndedAt        time.Time `json:"-"`
}

func (a *Activity) TurnStart() time.Time {
	if a == nil {
		return time.Time{}
	}
	if !a.TurnStartedAt.IsZero() {
		return a.TurnStartedAt
	}
	return a.BusySince
}

const FinishingGrace = 2 * time.Second

func (a *Activity) Finishing(now time.Time) {
	if a != nil && !a.EndedAt.IsZero() && !now.Before(a.EndedAt.Add(FinishingGrace)) {
		a.FinishingSince = a.EndedAt
	}
}

// Nothing is written while Stop hooks run, so only the clock can mark finishing.
func (a *Activity) FinishingDue(now time.Time) bool {
	return a != nil && !a.EndedAt.IsZero() && a.FinishingSince.IsZero() && !now.Before(a.EndedAt.Add(FinishingGrace))
}

// RunningTool is a tool call a turn started and has not had a result for.
type RunningTool struct {
	Name      string    `json:"name"`
	StartedAt time.Time `json:"startedAt,omitzero"`
}

// ActivityProgressStep is how far progress must move before a reading counts
// as changed, so a working session's row is not republished on every write.
const ActivityProgressStep = time.Minute

// SameActivity reports whether two readings say the same thing to a person:
// the same turn, tool and process, and progress within ActivityProgressStep.
func SameActivity(left, right *Activity) bool {
	if left == nil || right == nil {
		return left == right
	}
	if !left.BusySince.Equal(right.BusySince) || left.NoProcess != right.NoProcess || !left.FinishingSince.Equal(right.FinishingSince) {
		return false
	}
	if (left.Tool == nil) != (right.Tool == nil) || left.Tool != nil && (left.Tool.Name != right.Tool.Name || !left.Tool.StartedAt.Equal(right.Tool.StartedAt)) {
		return false
	}
	moved := left.LastProgressAt.Sub(right.LastProgressAt)
	return moved < ActivityProgressStep && moved > -ActivityProgressStep
}

// Plan is how far a session is through the task list its agent keeps:
// TaskCreate and TaskUpdate (or TodoWrite) for Claude, update_plan for Codex.
// Current is the step in progress, when one is.
type Plan struct {
	Done    int    `json:"done"`
	Total   int    `json:"total"`
	Current string `json:"current,omitempty"`
}

// SamePlan reports whether two readings show the same progress.
func SamePlan(left, right *Plan) bool {
	if left == nil || right == nil {
		return left == right
	}
	return *left == *right
}

// SameUsageLimit reports whether two readings name the same limit.
func SameUsageLimit(left, right *UsageLimit) bool {
	if left == nil || right == nil {
		return left == right
	}
	return left.ResetsAt.Equal(right.ResetsAt)
}

// SameTurnStop reports whether two readings name the same stopped turn.
func SameTurnStop(left, right *TurnStop) bool {
	if left == nil || right == nil {
		return left == right
	}
	return *left == *right
}

// SameBackground reports whether two readings list the same background work.
func SameBackground(left, right *BackgroundTasks) bool {
	if left == nil || right == nil {
		return left == right
	}
	if left.Running != right.Running || left.Source != right.Source || !left.Since.Equal(right.Since) || len(left.Tasks) != len(right.Tasks) {
		return false
	}
	for index, task := range left.Tasks {
		other := right.Tasks[index]
		if task.ID != other.ID || task.Kind != other.Kind || task.Description != other.Description || task.ParentID != other.ParentID || task.Ambient != other.Ambient || !task.Since.Equal(other.Since) {
			return false
		}
	}
	return true
}

// SameWaiting reports whether two waiting states describe the same question.
func SameWaiting(left, right *Waiting) bool {
	if left == nil || right == nil {
		return left == right
	}
	return left.Kind == right.Kind && left.ID == right.ID && left.Answerable == right.Answerable
}

// Session is one conversation. ID is the provider's native conversation id
// (Claude session id, Codex thread id) and never changes. RuntimeKind is what
// carries it now and picks its adapter. PID, Transport and Bridge (the Claude
// Remote Control id) describe the process currently attached to the
// conversation and can come and go. ForkedFrom is the conversation this one was
// branched from.
type Session struct {
	ID      string        `json:"id"`
	Surface SurfaceKind   `json:"surface"`
	Name    string        `json:"name"`
	Cwd     string        `json:"cwd"`
	PID     int           `json:"pid"`
	Status  SessionStatus `json:"status"`
	// Ended means the runtime no longer holds the session. A send resumes it.
	Ended           bool              `json:"ended,omitempty"`
	WaitingOn       *Waiting          `json:"waitingOn,omitempty"`
	BackgroundTasks *BackgroundTasks  `json:"backgroundTasks,omitempty"`
	UsageLimit      *UsageLimit       `json:"usageLimit,omitempty"`
	TurnStop        *TurnStop         `json:"turnStop,omitempty"`
	Settings        *ObservedSettings `json:"settings,omitempty"`
	Activity        *Activity         `json:"activity,omitempty"`
	Plan            *Plan             `json:"plan,omitempty"`
	Transcript      string            `json:"transcript"`
	HasLocal        bool              `json:"hasLocal"`
	Source          string            `json:"source,omitempty"`
	Transport       string            `json:"transport,omitempty"`
	RuntimeKind     RuntimeKind       `json:"runtimeKind,omitempty"`
	ConfiguredModel string            `json:"configuredModel,omitempty"`
	Bridge          string            `json:"bridge,omitempty"`
	ForkedFrom      string            `json:"forkedFrom,omitempty"`
	Entrypoint      string            `json:"entrypoint,omitempty"`
	LastActive      time.Time         `json:"lastActive"`
	StartedAt       time.Time         `json:"startedAt,omitzero"`
	Runtime         *Runtime          `json:"runtime,omitempty"`
	Subagent        *Subagent         `json:"subagent,omitempty"`
	Subagents       *SubagentRollup   `json:"subagents,omitempty"`
	Holders         []Holder          `json:"holders,omitempty"`
	ReadState       *ReadState        `json:"readState,omitempty"`
	HolderPID       int               `json:"-"`
	// SettledTranscript means the surface did not read the transcript for
	// Plan and TurnStop because it can no longer change, so the catalog keeps
	// the values it last stored.
	SettledTranscript bool `json:"-"`
	// PIDIdentity names the process behind PID by its start, so a later
	// process given the same pid is told apart from it. Empty when it could
	// not be read.
	PIDIdentity           string            `json:"-"`
	HolderStart           string            `json:"-"`
	TranscriptOffset      int64             `json:"-"`
	TranscriptOffsetSet   bool              `json:"-"`
	TranscriptIdentity    string            `json:"-"`
	CodexPendingEventUser bool              `json:"-"`
	CodexPendingEventTurn string            `json:"-"`
	CodexCurrentTurnID    string            `json:"-"`
	CodexToolWindow       CodexToolWindow   `json:"-"`
	ClaudeClosingTurn     ClaudeClosingTurn `json:"-"`

	// TranscriptFromStart says the session source has seen none of the
	// transcript, so a stream with no offset reads it from the start rather
	// than from its end.
	TranscriptFromStart bool `json:"-"`
}

// ObservedSettings are the model, effort and permission mode a running
// session's runtime reports now. A session nothing observes has none, rather than a
// value set earlier that a change in its own terminal would leave stale.
type ObservedSettings struct {
	Model      string `json:"model,omitempty"`
	Effort     string `json:"effort,omitempty"`
	Permission string `json:"permission,omitempty"`
}

func SameObservedSettings(a, b *ObservedSettings) bool {
	return (a == nil) == (b == nil) && (a == nil || *a == *b)
}

// Holder is one of several live processes that hold a conversation open, as
// when it is resumed or branched into a second terminal. A session lists its
// holders only when there are several; a write to it then names one holder by
// HolderPID or is refused, so no single process is chosen for it silently.
// Start identifies the process behind PID, so a pin to it never matches a
// later process that reuses the pid.
type Holder struct {
	PID       int           `json:"pid"`
	Start     string        `json:"start,omitempty"`
	TTY       string        `json:"tty,omitempty"`
	App       string        `json:"app,omitempty"`
	Cwd       string        `json:"cwd,omitempty"`
	Status    SessionStatus `json:"status"`
	StartedAt time.Time     `json:"startedAt,omitzero"`
}

func (h Holder) Label() string {
	var parts []string
	for _, part := range []string{h.App, h.TTY, filepath.Base(h.Cwd)} {
		if part != "" && part != "." && part != string(filepath.Separator) {
			parts = append(parts, part)
		}
	}
	return strings.Join(append(parts, fmt.Sprintf("pid %d", h.PID)), " · ")
}

// SharedConversationError refuses a write to a conversation that several live
// processes hold, naming each one and the target that reaches it.
type SharedConversationError struct {
	SessionID string
	Holders   []Holder
}

func (e SharedConversationError) Error() string {
	described, pins := e.describe()
	return fmt.Sprintf("Claude conversation %s is open in %d terminals: %s; send to one with %s, or close the others", e.SessionID, len(e.Holders), described, pins)
}

// Unpinnable is the error without its advice to pin one terminal, for an
// operation a pin cannot settle.
func (e SharedConversationError) Unpinnable() error { return sharedHolders{e} }

type sharedHolders struct{ SharedConversationError }

func (e sharedHolders) Error() string {
	described, _ := e.describe()
	return fmt.Sprintf("Claude conversation %s is open in %d terminals: %s", e.SessionID, len(e.Holders), described)
}

func (e sharedHolders) Unwrap() error { return e.SharedConversationError }

// HeldReason explains a queued message held because the conversation is
// open in several terminals, and the two ways to move it on.
func (e SharedConversationError) HeldReason() string {
	described, pins := e.describe()
	return fmt.Sprintf("Claude conversation %s is open in %d terminals: %s. This message is held and delivers once only one terminal is left open; to reach one now, send it fresh with %s", e.SessionID, len(e.Holders), described, pins)
}

func (e SharedConversationError) describe() (string, string) {
	described := make([]string, 0, len(e.Holders))
	pins := make([]string, 0, len(e.Holders))
	for _, holder := range e.Holders {
		detail := string(holder.Status)
		if holder.TTY != "" {
			detail = holder.TTY + ", " + detail
		}
		described = append(described, fmt.Sprintf("pid %d (%s)", holder.PID, detail))
		pins = append(pins, fmt.Sprintf("claude:%d", holder.PID))
	}
	return strings.Join(described, ", "), strings.Join(pins, " or ")
}

// ClaudeClosingTurn is a Claude turn whose end_turn message has been read but
// may still have content blocks to write. A stream that resumes at
// TranscriptOffset finishes it at the first record outside MessageID, or once
// its process records idle no earlier than At, provided the transcript bytes
// before that offset still match Anchor.
type ClaudeClosingTurn struct {
	TurnID    string
	MessageID string
	Key       string
	Anchor    string
	At        time.Time
}

// Subagent identifies a session spawned by another session. RootID is the
// family's top-level session: the single destination for messages sent to the
// family. Depth counts spawn hops from the root, so a direct child is 1.
type Subagent struct {
	ParentID string `json:"parentId"`
	RootID   string `json:"rootId"`
	Depth    int    `json:"depth"`
	Nickname string `json:"nickname,omitempty"`
	Role     string `json:"role,omitempty"`
}

// Delegated reports whether an agent, not the user, started the session: a
// spawned subagent, a `codex exec` run, or one of Codex's own review and
// compaction threads.
func (s Session) Delegated() bool {
	return s.Subagent != nil || s.Source == codexSourceExec || s.Source == codexSourceSubagent
}

// Session.Source holds a Codex source string, or the key of an object source.
const (
	codexSourceExec     = "exec"
	codexSourceSubagent = "subAgent"
)

// ConversationID is the root of a subagent's family, or the session itself.
func (s Session) ConversationID() string {
	if s.Subagent == nil {
		return s.ID
	}
	if s.Subagent.RootID != "" {
		return s.Subagent.RootID
	}
	if s.Subagent.ParentID != "" {
		return s.Subagent.ParentID
	}
	return s.ID
}

// SubagentRollup summarizes subagents a provider observes for a session
// without exposing them as sessions of their own (Claude Code subagents).
type SubagentRollup struct {
	Count   int `json:"count"`
	Working int `json:"working"`
}

type SessionSearchResult struct {
	Session Session `json:"session"`
	Snippet string  `json:"snippet,omitempty"`
}

// Codex reads every saved conversation per query: 5-9 s on 8 GB of history.
const SessionSearchBudget = 30 * time.Second

// found receives matches as they arrive; the returned results are authoritative.
type SessionSearcher interface {
	SearchSessions(ctx context.Context, query string, limit int, found func(SessionSearchResult)) ([]SessionSearchResult, error)
}

type ReadinessChecker interface {
	Ready(ctx context.Context) error
}

type LocalTranscriptProvider interface {
	RequiresLocalTranscript(*Session) bool
}

type TranscriptChecker interface {
	TranscriptOnDisk(*Session) bool
}

// TranscriptContinuer is implemented by an adapter whose transcript can move
// to a new file that continues the old one. It reports whether the session's
// current transcript continues the one last read at trustedPath with file
// identity trustedIdentity, and the items the move dropped from it.
type TranscriptContinuer interface {
	TranscriptContinuation(ctx context.Context, session *Session, trustedPath, trustedIdentity string) (dropped []TimelineItem, continues bool, err error)
}

// JournalDeriver is a local-transcript adapter that names the version of the
// journal it derives, so a journal derived by an older version is rebuilt.
type JournalDeriver interface {
	JournalDerivation() int
}

// TranscriptItemReader is implemented by an adapter that can derive again,
// from its transcript, every timeline item recorded at or after an offset.
type TranscriptItemReader interface {
	TranscriptItems(ctx context.Context, session *Session, request TranscriptItemsRequest) (*TranscriptItemsResult, error)
}

// TranscriptItemsRequest asks for the items recorded at or after From. A
// non-empty Identity must still name the transcript file, or the read fails
// with ErrTranscriptChanged; a positive MaxBytes refuses, with
// ErrTranscriptBacklog, a transcript that holds more than that past From.
type TranscriptItemsRequest struct {
	From     int64
	Identity string
	MaxBytes int64
}

// TranscriptItemsResult is the items read and where the transcript stood
// after them, which is where a source resumes following it.
type TranscriptItemsResult struct {
	Items             []TimelineItem
	End               int64
	Identity          string
	ClaudeClosingTurn ClaudeClosingTurn
}

func IsReadOnlySession(session *Session) bool {
	if session == nil || session.Surface != KindCodex {
		return false
	}
	return session.Transport == "readOnly" || session.Transport == ""
}

func ReadOnlySessionReason(session *Session) string {
	if !IsReadOnlySession(session) {
		return ""
	}
	return "Codex session is read only: Codex Desktop created it, or Codex recorded no creator, and the Desktop bridge is unavailable; run 'agenthail launch codex'"
}

type SendResult struct {
	UUID     string `json:"uuid"`
	Accepted bool   `json:"accepted"`
	Notice   string `json:"notice,omitempty"`
	// FromMode is the permission class a Claude peer message stated for its
	// sender: bypass, prompting, or empty when the sender's is unknown.
	FromMode string `json:"fromMode,omitempty"`
}

type DeliveryEvidence string

const (
	EvidenceSubmitted         DeliveryEvidence = "submitted"
	EvidenceQueued            DeliveryEvidence = "queued"
	EvidenceTransportAccepted DeliveryEvidence = "transport_accepted"
	EvidenceHeld              DeliveryEvidence = "held"
	EvidenceDelivered         DeliveryEvidence = "delivered"
	EvidenceReplyObserved     DeliveryEvidence = "reply_observed"
	EvidenceFailed            DeliveryEvidence = "failed"
	EvidenceUnknown           DeliveryEvidence = "unknown"
	EvidenceCanceled          DeliveryEvidence = "canceled"
)

type DeliveryOutcomeUnknownError struct {
	Err error
}

func (e DeliveryOutcomeUnknownError) Error() string {
	return fmt.Sprintf("delivery outcome is unknown: %v", e.Err)
}

func (e DeliveryOutcomeUnknownError) Unwrap() error { return e.Err }

func DeliveryOutcomeUnknown(err error) error {
	if err == nil {
		return nil
	}
	return DeliveryOutcomeUnknownError{Err: err}
}

func IsDeliveryOutcomeUnknown(err error) bool {
	var target DeliveryOutcomeUnknownError
	return errors.As(err, &target)
}

type DeliveryUnavailableError struct {
	Err error
}

func (e DeliveryUnavailableError) Error() string {
	return fmt.Sprintf("delivery did not start: %v", e.Err)
}

func (e DeliveryUnavailableError) Unwrap() error { return e.Err }

func DeliveryUnavailable(err error) error {
	if err == nil {
		return nil
	}
	return DeliveryUnavailableError{Err: err}
}

func IsDeliveryUnavailable(err error) bool {
	var target DeliveryUnavailableError
	return errors.As(err, &target)
}

// ErrDeliveryHeld marks an unavailable delivery whose target is running but
// cannot accept a message yet; the message waits in the queue until it can.
var ErrDeliveryHeld = errors.New("target is running but not reachable yet")

// ErrOpenIsTheDaemons refuses starting, forking or loading a conversation in
// any process but the daemon, the only one that can attach the conversation's
// agenthail MCP server.
var ErrOpenIsTheDaemons = errors.New("only the Agenthail daemon opens a conversation, so that it runs with its agenthail tools")

// ErrRouteChanged is a send that found its route gone before delivering
// anything. The session it was given now names the route to take, which the
// caller publishes before sending again.
var ErrRouteChanged = errors.New("the session's route changed before delivery")

// ErrInterruptedBeforeSend is a message an interrupt stopped before it reached the agent: it was not sent, and is not a failure.
var ErrInterruptedBeforeSend = errors.New("interrupted before the message reached the agent")

// ErrNothingToSteer is a steer that found the session idle: its turn ended
// before the steer reached it.
var ErrNothingToSteer = errors.New("session idle; nothing to steer")

func IsDeliveryHeld(err error) bool {
	return IsDeliveryUnavailable(err) && errors.Is(err, ErrDeliveryHeld)
}

// DeliveryRefused marks an unavailable delivery the target refused to start,
// such as a resume Claude declines. The message waits in the queue, but only a
// person can clear the reason, so the refusal is announced.
func DeliveryRefused(err error) error {
	if err == nil {
		return nil
	}
	return DeliveryUnavailable(refusedError{err: err})
}

func IsDeliveryRefused(err error) bool {
	var target refusedError
	return IsDeliveryUnavailable(err) && errors.As(err, &target)
}

type refusedError struct{ err error }

func (e refusedError) Error() string { return e.err.Error() }
func (e refusedError) Unwrap() error { return e.err }

type DeliveryTerminalKind string

const (
	DeliveryTargetMissing        DeliveryTerminalKind = "target_missing"
	DeliveryAuthenticationNeeded DeliveryTerminalKind = "authentication_needed"
	DeliveryAccessDenied         DeliveryTerminalKind = "access_denied"
	DeliveryInvalidRequest       DeliveryTerminalKind = "invalid_request"
	DeliveryOwnershipConflict    DeliveryTerminalKind = "ownership_conflict"
	DeliverySigninOff            DeliveryTerminalKind = "signin_off"
	DeliverySigninUnreadable     DeliveryTerminalKind = "signin_unreadable"
	DeliverySigninUnavailable    DeliveryTerminalKind = "signin_unavailable"
	DeliveryHostUnproven         DeliveryTerminalKind = "host_unproven"
)

type DeliveryTerminalError struct {
	Err  error
	Kind DeliveryTerminalKind
}

func (e DeliveryTerminalError) Error() string {
	if e.Kind != "" {
		return fmt.Sprintf("delivery rejected [%s]: %v", deliveryTerminalLabel(e.Kind), e.Err)
	}
	return fmt.Sprintf("delivery rejected: %v", e.Err)
}

func deliveryTerminalLabel(kind DeliveryTerminalKind) string {
	switch kind {
	case DeliveryTargetMissing:
		return "target missing"
	case DeliveryAuthenticationNeeded:
		return "authentication needed"
	case DeliveryAccessDenied:
		return "access denied"
	case DeliveryInvalidRequest:
		return "invalid request"
	case DeliveryOwnershipConflict:
		return "session ownership conflict"
	case DeliverySigninOff:
		return "browser sign-in turned off"
	case DeliverySigninUnreadable:
		return "browser sign-in unreadable"
	case DeliverySigninUnavailable:
		return "no browser on this computer"
	case DeliveryHostUnproven:
		return "host not paired back"
	default:
		return "delivery rejected"
	}
}

func (e DeliveryTerminalError) Unwrap() error { return e.Err }

func DeliveryTerminal(err error, kinds ...DeliveryTerminalKind) error {
	if err == nil {
		return nil
	}
	var kind DeliveryTerminalKind
	if len(kinds) > 0 {
		kind = kinds[0]
	}
	return DeliveryTerminalError{Err: err, Kind: kind}
}

func IsDeliveryTerminal(err error) bool {
	var target DeliveryTerminalError
	return errors.As(err, &target)
}

func DeliveryTerminalReason(err error) DeliveryTerminalKind {
	var target DeliveryTerminalError
	if errors.As(err, &target) {
		return target.Kind
	}
	return ""
}

type SendOptions struct {
	TurnOptions
	Model           string `json:"model,omitempty"`
	SourceSessionID string `json:"sourceSessionId,omitempty"`
	BusyDelivery    string `json:"busyDelivery,omitempty"`
	Author          Author `json:"-"`
	// PersonName names the person on a message they sent from a paired
	// host, which knows them by the name that host has for them.
	PersonName string `json:"-"`
	// Uploads are the person's attached files. Route.Send turns them into
	// Images for a route that takes image input and into stored paths in the
	// message text for everything else.
	Uploads Uploads `json:"-"`
	Images  Uploads `json:"-"`
	// SteersUploads says the dispatcher found this session's steer can carry
	// these uploads, so the row may keep busy delivery steer.
	SteersUploads bool `json:"-"`
	// SentAt is when the sender sent a message that reaches this host later,
	// as one a paired host held while this host was unreachable; zero is now.
	SentAt time.Time `json:"-"`
}

// HoldsForQueue reports whether the send carries parts no steer can deliver,
// so it must wait in the queue for a turn of its own.
func (o SendOptions) HoldsForQueue() bool {
	return o.Model != "" || !o.TurnOptions.Empty()
}

// QueuesAsSteer reports whether a queued row keeps its steer delivery.
func (o SendOptions) QueuesAsSteer() bool {
	return !o.HoldsForQueue() && (len(o.Uploads) == 0 || o.SteersUploads)
}

// Author records who wrote a message. A composer declares AuthorPerson when a
// person typed it; any send that does not declare it is unattributed.
type Author string

const AuthorPerson Author = "person"

// No request may declare AuthorAgenthail; it is derived from the system sender.
const AuthorAgenthail Author = "agenthail"

func (o SendOptions) RouteAuthor() Author {
	if o.SourceSessionID == SystemSessionID {
		return AuthorAgenthail
	}
	return o.Author
}

// HumanTurnSender delivers a person's message as that session's own user
// turn, separate from the peer transport agents use to message each other.
type HumanTurnSender interface {
	SendHumanTurn(ctx context.Context, sess *Session, message string, images Uploads) (*SendResult, error)
}

// RouteRefresher re-reads what a session's live process offers now, so a send
// routes on that rather than on a row read earlier.
type RouteRefresher interface {
	RefreshRoute(ctx context.Context, sess *Session)
}

func SameRoute(a, b Session) bool {
	return a.Bridge == b.Bridge && a.Transport == b.Transport && a.PID == b.PID
}

type AgenthailTurnSender interface {
	SendAgenthailTurn(ctx context.Context, sess *Session, message string) (*SendResult, error)
}

var ErrNotOwnTurn = errors.New("another session's words never become a Claude session's own turn; they go to its peer socket")

// ImageRouter is implemented by an adapter whose runtime takes images as
// model input on some routes. Every other route receives each upload as its
// stored path in the message text.
type ImageRouter interface {
	NativeImages(session *Session, route Route) bool
}

type sourceSessionIDContextKey struct{}

func WithSourceSessionID(ctx context.Context, id string) context.Context {
	return context.WithValue(ctx, sourceSessionIDContextKey{}, id)
}

func SourceSessionID(ctx context.Context) string {
	if ctx == nil {
		return ""
	}
	id, _ := ctx.Value(sourceSessionIDContextKey{}).(string)
	return id
}

type authorContextKey struct{}

func WithAuthor(ctx context.Context, author Author) context.Context {
	return context.WithValue(ctx, authorContextKey{}, author)
}

func ContextAuthor(ctx context.Context) Author {
	if ctx == nil {
		return ""
	}
	author, _ := ctx.Value(authorContextKey{}).(Author)
	return author
}

type replyTargetContextKey struct{}

// WithReplyTarget carries how the target's host addresses the sender, so a
// surface can name the sender in a form a reply reaches.
func WithReplyTarget(ctx context.Context, target string) context.Context {
	return context.WithValue(ctx, replyTargetContextKey{}, target)
}

func ReplyTarget(ctx context.Context) string {
	if ctx == nil {
		return ""
	}
	target, _ := ctx.Value(replyTargetContextKey{}).(string)
	return target
}

type senderAddressContextKey struct{}

// WithSenderAddress carries how the target's host addresses the agent
// session a message is from, so a surface that delivers it outside the peer
// transport can say whose words it is.
func WithSenderAddress(ctx context.Context, address string) context.Context {
	return context.WithValue(ctx, senderAddressContextKey{}, address)
}

func SenderAddress(ctx context.Context) string {
	if ctx == nil {
		return ""
	}
	address, _ := ctx.Value(senderAddressContextKey{}).(string)
	return address
}

type personNameContextKey struct{}

// WithPersonName names the person a message is from, for the route that
// says who wrote it.
func WithPersonName(ctx context.Context, name string) context.Context {
	return context.WithValue(ctx, personNameContextKey{}, name)
}

func PersonName(ctx context.Context) string {
	if ctx == nil {
		return ""
	}
	name, _ := ctx.Value(personNameContextKey{}).(string)
	return name
}

type SessionStartOptions struct {
	TurnOptions
	LaunchSettings
	Name           string `json:"name,omitempty"`
	Agent          string `json:"agent,omitempty"`
	PermissionMode string `json:"permissionMode,omitempty"`
	ConfigRoot     string `json:"configRoot,omitempty"`
	Message        string `json:"message"`
	Cwd            string `json:"cwd,omitempty"`
	Model          string `json:"model,omitempty"`
	ApprovalPolicy string `json:"approvalPolicy,omitempty"`
}

type SessionStarter interface {
	StartSession(ctx context.Context, options SessionStartOptions) (*Session, *SendResult, error)
}

type OptionSender interface {
	SendWithOptions(ctx context.Context, sess *Session, message string, options SendOptions) (*SendResult, error)
}

// Waker is a surface whose sends first wake a session that cannot take a
// message as it is, such as a closed Claude conversation they resume.
type Waker interface {
	NeedsWake(ctx context.Context, sess *Session) bool
}

// RuntimeStopper is a surface whose sends start a session's stopped runtime.
type RuntimeStopper interface {
	RuntimeStopped(ctx context.Context, sess *Session) bool
}

// RuntimeRunner reports whether a session's process or thread runs now, from
// what the surface already holds rather than a new probe.
type RuntimeRunner interface {
	RuntimeRunning(sess *Session) bool
}

// ConversationKeeper is a surface that can tell a conversation it would
// resume from one whose history is gone.
type ConversationKeeper interface {
	ConversationState(ctx context.Context, sess *Session) (ConversationState, error)
}

// A surface listing only running processes: an omission means the process ended.
type EndedConversations interface {
	EndedConversation(transcript string) (resumable bool, changed time.Time)
}

type UnseenConversations interface {
	UnseenConversations(known func(id string) bool) []Session
	ConversationEntrypoint(transcript string) string
}

// Gone needs positive evidence; anything short of it is Unknown.
type ConversationState int

const (
	ConversationUnknown ConversationState = iota
	ConversationLive
	ConversationResumable
	ConversationGone
)

func (s ConversationState) String() string {
	switch s {
	case ConversationLive:
		return "live"
	case ConversationResumable:
		return "resumable"
	case ConversationGone:
		return "gone"
	}
	return "unknown"
}

type SessionAccessChecker interface {
	EnsureWritable(ctx context.Context, sess *Session) error
}

func EnsureWritableSession(ctx context.Context, adapter Surface, sess *Session) error {
	if checker, ok := adapter.(SessionAccessChecker); ok {
		if err := checker.EnsureWritable(ctx, sess); err != nil {
			return err
		}
	}
	if IsReadOnlySession(sess) {
		return errors.New(ReadOnlySessionReason(sess))
	}
	return nil
}

// LiveProcessChecker is implemented by an adapter whose check for an action
// that reaches only the live process already holding a session, and never
// starts one, is narrower than its write check: answering a request,
// interrupting or steering the running turn, or changing a setting of the
// running process. Such an action cannot open a second copy of the
// conversation, so it is not held while that is unknown.
type LiveProcessChecker interface {
	EnsureLiveProcess(ctx context.Context, sess *Session) error
}

// EnsureLiveProcessSession checks a session before an action that reaches
// only its live process; an adapter that draws no such line takes its write
// check.
func EnsureLiveProcessSession(ctx context.Context, adapter Surface, sess *Session) error {
	if checker, ok := adapter.(LiveProcessChecker); ok {
		return checker.EnsureLiveProcess(ctx, sess)
	}
	return EnsureWritableSession(ctx, adapter, sess)
}

type ModelOption struct {
	ID                        string   `json:"id"`
	DisplayName               string   `json:"displayName"`
	Description               string   `json:"description,omitempty"`
	Default                   bool     `json:"default,omitempty"`
	AllowsCustom              bool     `json:"allowsCustom,omitempty"`
	SupportedReasoningEfforts []string `json:"supportedReasoningEfforts,omitempty"`
	DefaultReasoningEffort    string   `json:"defaultReasoningEffort,omitempty"`
	ServiceTiers              []string `json:"serviceTiers,omitempty"`
}

type ModelLister interface {
	Models(ctx context.Context) ([]ModelOption, error)
}

type HealthChecker interface {
	Health(ctx context.Context) error
}

type RuntimeProblem string

const (
	RuntimeBridgeUnavailable  RuntimeProblem = "bridge-unavailable"
	RuntimeDesktopUnreachable RuntimeProblem = "desktop-unreachable"
	RuntimeCodexMissing       RuntimeProblem = "codex-missing"
	RuntimeStopped            RuntimeProblem = "runtime-stopped"
	RuntimeUnsupervised       RuntimeProblem = "unsupervised"
)

type RuntimeStatus struct {
	Name        string         `json:"name"`
	Reachable   bool           `json:"reachable"`
	Durable     bool           `json:"durable"`
	Backend     string         `json:"backend,omitempty"`
	Problem     RuntimeProblem `json:"problem,omitempty"`
	Detail      string         `json:"detail,omitempty"`
	Remediation string         `json:"remediation,omitempty"`
	Notes       []RuntimeNote  `json:"notes,omitempty"`
	AppServer   *AppServer     `json:"appServer,omitempty"`
}

type RuntimeNote struct {
	Problem     RuntimeProblem `json:"problem"`
	Message     string         `json:"message"`
	Remediation string         `json:"remediation,omitempty"`
}

type RuntimeStatusProvider interface {
	RuntimeStatus(ctx context.Context) RuntimeStatus
}

type RuntimeEnsurer interface {
	EnsureRuntime(ctx context.Context) error
}

// CompactTurnID is the ActiveTurnID of a session compacting its conversation between turns: busy, but in no turn.
const CompactTurnID = "compact"

type TurnObservation struct {
	Status         SessionStatus `json:"status"`
	ActiveTurnID   string        `json:"activeTurnId,omitempty"`
	TerminalTurnID string        `json:"terminalTurnId,omitempty"`
	// TerminalError is why TerminalTurnID ended, when it ended with no reply to carry it.
	TerminalError string `json:"terminalError,omitempty"`
	// TerminalAt is when TerminalTurnID ended, zero when the surface does not say.
	TerminalAt time.Time `json:"-"`
	// TurnUnconfirmed means the newest turn can't be told apart from a running one.
	TurnUnconfirmed bool   `json:"turnUnconfirmed,omitempty"`
	CompletedTurnID string `json:"completedTurnId,omitempty"`
	// InputTurnIDs are the inputs CompletedTurnID read: the prompt that started
	// it and any message it took in while running.
	InputTurnIDs    []string         `json:"inputTurnIds,omitempty"`
	WaitingOn       *Waiting         `json:"waitingOn,omitempty"`
	WaitingUnknown  bool             `json:"-"`
	BackgroundTasks *BackgroundTasks `json:"backgroundTasks,omitempty"`
	UsageLimit      *UsageLimit      `json:"usageLimit,omitempty"`
	TurnStop        *TurnStop        `json:"turnStop,omitempty"`
	Activity        *Activity        `json:"activity,omitempty"`
	Ended           *Activity        `json:"-"`
	Plan            *Plan            `json:"plan,omitempty"`
	// LimitStop is a last turn a usage limit refused, kept after the limit
	// resets since nothing has run in the session since.
	LimitStop *LimitStop `json:"limitStop,omitempty"`
	// UsageAccount names the usage account the session's turns draw on, so
	// sessions on one account share its limits.
	UsageAccount string `json:"usageAccount,omitempty"`
	// SettledAt is when the last turn ended without an error.
	SettledAt time.Time `json:"settledAt,omitzero"`
	// CompletedAt is when the turn CompletedTurnID names ended; zero when the surface doesn't say.
	CompletedAt time.Time `json:"completedAt,omitzero"`
	// Unheld reports that no runtime that could run the session holds it and it has been quiet, so no turn of it is running.
	Unheld bool         `json:"-"`
	Reply  *ReplyResult `json:"reply,omitempty"`
	// Questions is what the session's own question tool asked and what was
	// answered, from its newest items; nil when they were not read.
	Questions *ProviderQuestions `json:"-"`
	// PeerHolds are the peer messages the session held for the person to
	// approve, newest last.
	PeerHolds []PeerHold `json:"-"`
}

// UsageLimitReader reads what a session's transcript alone says about its
// usage limits, asking no process that may hold the session.
type UsageLimitReader interface {
	// UsageLimitTranscripts returns a lookup of a session's transcript, or
	// "" while it has none, over one listing of the transcripts, so a sweep
	// lists them once however many sessions it reads.
	UsageLimitTranscripts() func(*Session) string
	ReadUsageLimit(ctx context.Context, sess *Session, transcript string) (UsageLimitEvidence, error)
	// UsageLimitRules is raised when ReadUsageLimit would answer differently
	// for a transcript it has read before, so each is read once more.
	UsageLimitRules() int
}

type UsageLimitEvidence struct {
	Account   string
	SettledAt time.Time
	Stop      *LimitStop
}

// LimitStop is a session's last turn, refused by a usage limit. TurnID is the
// refused turn; ResetsAt is when the limit lifts, when the provider said.
type LimitStop struct {
	TurnID    string    `json:"turnId"`
	RefusedAt time.Time `json:"refusedAt"`
	ResetsAt  time.Time `json:"resetsAt,omitzero"`
}

type ReplyResult struct {
	Text     string `json:"text"`
	UserText string `json:"userText"` // last user message (for context)
	Done     bool   `json:"done"`
	Error    string `json:"error"`
	Source   string `json:"source,omitempty"`
}

// Exchange is a prompt and the reply that ended its turn. Origin names who
// sent a prompt that was not typed by the person: "peer", with Sender naming
// the agent, or a prompt the provider injected, such as "task-notification".
type Exchange struct {
	User      string        `json:"user"`
	Shown     string        `json:"shown,omitempty"`
	Origin    string        `json:"origin,omitempty"`
	Sender    string        `json:"sender,omitempty"`
	Assistant string        `json:"assistant"`
	Timestamp time.Time     `json:"timestamp"`
	Source    string        `json:"source,omitempty"`
	Turn      *TurnMetadata `json:"turn,omitempty"`
	// Command marks a built-in command the provider ran without a model
	// turn; its Assistant is what the command printed, not a reply.
	Command bool `json:"command,omitempty"`
}

type StreamEvent struct {
	Role             string           `json:"role,omitempty"`
	Origin           string           `json:"origin,omitempty"`
	Sender           string           `json:"sender,omitempty"`
	Title            string           `json:"title,omitempty"`
	Status           string           `json:"status,omitempty"`
	Phase            string           `json:"phase,omitempty"`
	ResetsAt         string           `json:"resetsAt,omitempty"`
	CallID           string           `json:"callId,omitempty"`
	Attachment       *Attachment      `json:"attachment,omitempty"`
	Files            []AttachedFile   `json:"files,omitempty"`
	Truncated        bool             `json:"truncated,omitempty"`
	TruncationReason string           `json:"truncationReason,omitempty"`
	ID               string           `json:"id,omitempty"`
	ProviderKey      string           `json:"providerKey,omitempty"`
	Version          uint64           `json:"version,omitempty"`
	Operation        string           `json:"operation,omitempty"`
	Final            bool             `json:"final,omitempty"`
	TurnID           string           `json:"turnId,omitempty"`
	MessageID        string           `json:"messageId,omitempty"`
	PromptID         string           `json:"promptId,omitempty"`
	TurnStart        bool             `json:"turnStart,omitempty"`
	Timestamp        time.Time        `json:"timestamp,omitzero"`
	Kind             string           `json:"kind"`
	Text             string           `json:"text"`
	Context          *ContextUsage    `json:"context,omitempty"`
	Goal             *GoalState       `json:"goal,omitempty"`
	Commands         *RuntimeCommands `json:"commands,omitempty"`
	Turn             *TurnMetadata    `json:"turn,omitempty"`
	Agent            *AgentMessage    `json:"agent,omitempty"`
}

type StreamEventClass string

const (
	StreamEventMessage    StreamEventClass = "message"
	StreamEventToolCall   StreamEventClass = "tool_call"
	StreamEventToolResult StreamEventClass = "tool_result"
	StreamEventTerminal   StreamEventClass = "terminal"
	StreamEventOther      StreamEventClass = "other"
)

func (e StreamEvent) Class() StreamEventClass {
	switch e.Kind {
	case "text", "message", "assistant":
		return StreamEventMessage
	case "tool_use", "toolCall", "tool_call":
		return StreamEventToolCall
	case "tool_result", "toolResult":
		return StreamEventToolResult
	case "done", "source-error":
		return StreamEventTerminal
	default:
		return StreamEventOther
	}
}

func (e StreamEvent) Failed() bool {
	if e.Class() != StreamEventTerminal {
		return false
	}
	switch e.Status {
	case "failed", "error", "cancelled", "canceled":
		return true
	default:
		return e.Kind == "source-error"
	}
}

// FailureReason is why a failed terminal event failed: the text a failed
// turn's end carries, such as an API refusal, else its status.
func (e StreamEvent) FailureReason() string {
	for _, reason := range []string{e.Text, e.Status} {
		if reason != "" {
			return reason
		}
	}
	return "terminal failure"
}

func StreamEventDelta(event StreamEvent, previous string) string {
	if strings.HasPrefix(event.Text, previous) {
		return strings.TrimPrefix(event.Text, previous)
	}
	return event.Text
}

type ContextUsage struct {
	UsedTokens            int64        `json:"usedTokens"`
	ContextWindow         int64        `json:"contextWindow"`
	CumulativeTokens      int64        `json:"cumulativeTokens,omitempty"`
	InputTokens           int64        `json:"inputTokens,omitempty"`
	CachedInputTokens     int64        `json:"cachedInputTokens,omitempty"`
	OutputTokens          int64        `json:"outputTokens,omitempty"`
	ReasoningOutputTokens int64        `json:"reasoningOutputTokens,omitempty"`
	Compacting            bool         `json:"compacting"`
	CompactionCount       int          `json:"compactionCount"`
	LastCompactedAt       time.Time    `json:"lastCompactedAt,omitzero"`
	PreCompactTokens      int64        `json:"preCompactTokens,omitempty"`
	PostCompactTokens     int64        `json:"postCompactTokens,omitempty"`
	ReclaimedTokens       int64        `json:"reclaimedTokens,omitempty"`
	WindowEstimated       bool         `json:"windowEstimated,omitempty"`
	ContextWindowSource   string       `json:"contextWindowSource,omitempty"`
	AutoCompact           *AutoCompact `json:"autoCompact,omitempty"`
	UpdatedAt             time.Time    `json:"updatedAt,omitzero"`
}

func (u ContextUsage) SameFigures(other ContextUsage) bool {
	if (u.AutoCompact == nil) != (other.AutoCompact == nil) || u.AutoCompact != nil && *u.AutoCompact != *other.AutoCompact {
		return false
	}
	if !u.LastCompactedAt.Equal(other.LastCompactedAt) {
		return false
	}
	u.AutoCompact, other.AutoCompact = nil, nil
	u.LastCompactedAt, other.LastCompactedAt = time.Time{}, time.Time{}
	u.UpdatedAt, other.UpdatedAt = time.Time{}, time.Time{}
	return u == other
}

// AutoCompact is when the running agent compacts its context, as it
// reports it. Window and Threshold are absent while autocompact is off;
// DecidedBy is the agent's own name for the input that set the window.
type AutoCompact struct {
	Enabled   bool   `json:"enabled"`
	Window    int64  `json:"window,omitempty"`
	Threshold int64  `json:"threshold,omitempty"`
	DecidedBy string `json:"decidedBy,omitempty"`
	Source    string `json:"source"`
}

const AutoCompactSourceRuntime = "runtime"

type ContextUsageProvider interface {
	ContextUsage(ctx context.Context, sess *Session) (*ContextUsage, error)
}

// RuntimeCommand is a command or skill the session's runtime runs when a
// person's message starts with Insert, "/name" or "$name".
type RuntimeCommand struct {
	Name         string `json:"name"`
	Description  string `json:"description"`
	ArgumentHint string `json:"argumentHint"`
	Insert       string `json:"insert"`
}

// RuntimeCommands is what a person can run in a session from its composer.
// Unavailable, when set, says why the route a person's message takes runs no
// commands, and Commands is then empty.
type RuntimeCommands struct {
	Commands    []RuntimeCommand `json:"commands"`
	Unavailable string           `json:"unavailable"`
}

// CommandsProvider lists the commands a person's message to the session runs.
type CommandsProvider interface {
	Commands(ctx context.Context, sess *Session) (*RuntimeCommands, error)
}

// GoalUpdate is the typed control payload supported by Codex thread/goal/set.
// A nil field is omitted, except ClearTokenBudget, which explicitly sends a
// JSON null token budget.
type GoalUpdate struct {
	Objective        *string `json:"objective,omitempty"`
	Status           *string `json:"status,omitempty"`
	TokenBudget      *int64  `json:"tokenBudget,omitempty"`
	ClearTokenBudget bool    `json:"-"`
}

type GoalController interface {
	UpdateGoal(context.Context, *Session, GoalUpdate) error
}

// GoalCommandRunner is a surface whose session sets and clears its goal by
// running a command as its own turn, so a busy session takes it once idle.
type GoalCommandRunner interface {
	// GoalCommand is the command that sets objective on the session, or clears
	// its goal when objective is empty, or why the session would refuse it.
	GoalCommand(sess *Session, objective string) (string, error)
	// RunGoalCommand runs command on an idle session and returns once the
	// session reports its outcome.
	RunGoalCommand(ctx context.Context, sess *Session, command string) error
}

type Capabilities struct {
	Send   bool `json:"send"`
	Stream bool `json:"stream"`
	Reply  bool `json:"reply"`
	// Goal is a session whose goal is paused, resumed and budgeted here, and
	// whose goal events relay.
	Goal bool `json:"goal"`
	// GoalSet is a session whose goal is set, replaced and cleared here.
	GoalSet bool `json:"goalSet"`
	// GoalStatus is a session whose goal status GoalGet reads.
	GoalStatus bool `json:"goalStatus"`
	Compact    bool `json:"compact"`
	Model      bool `json:"model"`
	Interrupt  bool `json:"interrupt"`
	Steer      bool `json:"steer"`
	// SteerImages is a steer that carries images into the running turn.
	SteerImages bool `json:"steerImages"`
	Attach      bool `json:"attach"`
	// Respond and PermissionMode are a session whose open requests a person
	// answers here and whose permission mode changes while it runs.
	Respond        bool `json:"respond"`
	PermissionMode bool `json:"permissionMode"`
	// Commands is a session that takes Claude Remote Control's context, usage,
	// status, effort and rename commands.
	Commands bool `json:"commands"`
	// PersonMessage is how a person's message reaches the session.
	PersonMessage PersonMessage `json:"personMessage"`
	// RemoteControl is an install where /remote-control in the session's terminal makes a person's message their turn.
	RemoteControl bool `json:"remoteControl"`
	// Lifecycle is what the session's runtime does to the session itself.
	Lifecycle Lifecycle `json:"lifecycle"`
}

// The zero PersonMessage serializes as "turn": only an adapter that knows a person's message arrives as a note says so.
type PersonMessage string

const (
	PersonTurn PersonMessage = "turn"
	PersonNote PersonMessage = "note"
)

func (p PersonMessage) MarshalText() ([]byte, error) {
	if p == PersonNote {
		return []byte(PersonNote), nil
	}
	return []byte(PersonTurn), nil
}

// Lifecycle names the operations on a session's process that its runtime
// supports: report its state, read its log, stop it, start it again, and
// adopt it, reopening it in Agenthail's host.
type Lifecycle struct {
	Status bool `json:"status"`
	Logs   bool `json:"logs"`
	Stop   bool `json:"stop"`
	Resume bool `json:"resume"`
	Adopt  bool `json:"adopt"`
}

type SessionCapabilities struct {
	Capabilities
	ReadOnly       bool   `json:"readOnly"`
	ReadOnlyReason string `json:"readOnlyReason,omitempty"`
}

// SessionCapabilitySource is implemented by an adapter whose capabilities
// differ by session. Every other adapter's sessions have its Capabilities.
type SessionCapabilitySource interface {
	SessionCapabilities(session *Session) Capabilities
}

// CapabilitiesFor is what the adapter can do for the session.
func CapabilitiesFor(adapter Surface, session *Session) Capabilities {
	if source, ok := adapter.(SessionCapabilitySource); ok {
		return source.SessionCapabilities(session)
	}
	return adapter.Capabilities()
}

// SteerSource is implemented by an adapter that can tell whether it steers a
// session without working out the session's other capabilities.
type SteerSource interface {
	Steers(session *Session) bool
}

// CanSteer is EffectiveCapabilities(adapter, session).Steer.
func CanSteer(adapter Surface, session *Session) bool {
	if IsReadOnlySession(session) {
		return false
	}
	if source, ok := adapter.(SteerSource); ok {
		return source.Steers(session)
	}
	return CapabilitiesFor(adapter, session).Steer
}

// EffectiveCapabilities is what may be done to the session: nothing when it is
// read-only, otherwise what its adapter can do for it.
func EffectiveCapabilities(adapter Surface, session *Session) SessionCapabilities {
	if IsReadOnlySession(session) {
		return SessionCapabilities{ReadOnly: true, ReadOnlyReason: ReadOnlySessionReason(session)}
	}
	return SessionCapabilities{Capabilities: CapabilitiesFor(adapter, session)}
}

type Surface interface {
	Name() SurfaceKind
	// RuntimeKinds are the runtimes whose sessions this adapter serves.
	RuntimeKinds() []RuntimeKind
	List(ctx context.Context) ([]Session, error)
	Resolve(ctx context.Context, target string) (*Session, error)
	Observe(ctx context.Context, sess *Session) (*TurnObservation, error)
	Send(ctx context.Context, sess *Session, message string) (*SendResult, error)
	Reply(ctx context.Context, sess *Session, limit int) (*ReplyResult, error)
	Tail(ctx context.Context, sess *Session, n int) ([]Exchange, error)
	Stream(ctx context.Context, sess *Session, uuid string, onEvent func(StreamEvent), timeout time.Duration) error
	GoalSet(ctx context.Context, sess *Session, text string) error
	GoalClear(ctx context.Context, sess *Session) error
	GoalGet(ctx context.Context, sess *Session) (*GoalState, error)
	Compact(ctx context.Context, sess *Session) error
	Model(ctx context.Context, sess *Session, name string) (string, error)
	Interrupt(ctx context.Context, sess *Session) error
	Steer(ctx context.Context, sess *Session, message string) error
	Capabilities() Capabilities
}

// TurnInterrupter accepts interruption only when the adapter can verify the
// exact active turn selected by the caller.
type TurnInterrupter interface {
	InterruptTurn(context.Context, *Session, string) error
}

// LocalStatusSource lets the catalog follow a listed session's status between
// discovery passes from local files alone, without provider calls.
// LocalStatusFiles names the files whose change can change the status;
// LocalStatus re-derives Status and LastActive from them by the same rule List
// applies, so a discovery pass never reverts a status the files still support.
type LocalStatusSource interface {
	LocalStatusFiles(session Session) []string
	LocalStatus(ctx context.Context, session Session) (Session, error)
}

// BackgroundSource reads a session's background work when its turns cannot be observed.
type BackgroundSource interface {
	Background(ctx context.Context, session Session) *BackgroundTasks
}

// CatalogLister lists sessions for the daemon catalog and reports whether the
// result enumerates every session the runtime holds. Only a complete result
// retires the sessions it omits. Adapters without it list completely.
type CatalogLister interface {
	CatalogList(ctx context.Context) ([]Session, bool, error)
}

// CatalogWatcher names the folders where a new session of the surface first
// appears, so the daemon can list the surface as soon as an entry is created
// there instead of at its next discovery pass. They are asked again after
// every pass and every wake, so they may follow the date or the config roots.
type CatalogWatcher interface {
	CatalogWatchDirs() []string
}

// CatalogNotifier reports that one of the surface's sessions may have changed
// in a way its files do not show, so the daemon lists the surface at once
// rather than at its next discovery pass. NotifyCatalog runs until ctx ends
// and calls changed for each report.
type CatalogNotifier interface {
	NotifyCatalog(ctx context.Context, changed func())
}

func DeriveName(explicit, preview string, maxLen int) string {
	if explicit != "" {
		return truncate(explicit, maxLen)
	}
	_, words := PromptWords(strings.TrimSpace(preview))
	return firstLine(words, maxLen)
}

func firstLine(s string, maxLen int) string {
	s = strings.TrimSpace(s)
	if s == "" {
		return ""
	}
	if i := strings.IndexByte(s, '\n'); i >= 0 {
		s = s[:i]
	}
	s = strings.TrimSpace(s)
	return truncate(s, maxLen)
}

func truncate(s string, n int) string {
	if n <= 0 {
		return ""
	}
	runes := []rune(s)
	if len(runes) <= n {
		return s
	}
	return string(runes[:n])
}

func TruncateString(s string, n int) string { return truncate(s, n) }

var ErrUnsupported = errUnsupported{}

var ErrStreamWindow = errors.New("stream window elapsed")

var ErrSessionNotFound = errors.New("no session matched")

var ErrNoTarget = errors.New("a session target is required")

func NoTarget(target string) bool {
	return strings.TrimSpace(strings.TrimPrefix(strings.TrimSpace(target), "@")) == ""
}

type errUnsupported struct{}

func (errUnsupported) Error() string { return "operation not supported by this surface" }
func (errUnsupported) Is(target error) bool {
	_, ok := target.(errUnsupported)
	return ok
}
