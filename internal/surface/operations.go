package surface

import (
	"context"
	"encoding/json"
	"fmt"
)

type TurnOptions struct {
	ServiceTier  string          `json:"serviceTier,omitempty"`
	OutputSchema json.RawMessage `json:"outputSchema,omitempty"`
}

func (o TurnOptions) Empty() bool {
	return o.ServiceTier == "" && len(o.OutputSchema) == 0
}
func (o TurnOptions) Validate(kind SurfaceKind) error {
	if o.Empty() {
		return nil
	}
	if kind != KindCodex {
		return fmt.Errorf("advanced turn options require Codex")
	}
	if o.ServiceTier != "" && o.ServiceTier != "default" && o.ServiceTier != "fast" && o.ServiceTier != "flex" {
		return fmt.Errorf("service tier must be default, fast, or flex")
	}
	if len(o.OutputSchema) > 0 {
		var schema map[string]any
		if len(o.OutputSchema) > 64<<10 || json.Unmarshal(o.OutputSchema, &schema) != nil || schema == nil {
			return fmt.Errorf("output schema must be a JSON object, at most 64 KiB")
		}
	}
	return nil
}

// ForkOptions name where a fork's history ends. BeforeTurnID asks for the
// history before a turn; the daemon turns it into LastTurnID from the
// session's journal, so a surface only sees LastTurnID.
type ForkOptions struct {
	Model        string `json:"model,omitempty"`
	LastTurnID   string `json:"lastTurnId,omitempty"`
	BeforeTurnID string `json:"beforeTurnId,omitempty"`
}
type SessionForker interface {
	ForkSession(context.Context, *Session, ForkOptions) (*Session, error)
}

var LifecycleOperations = []string{"status", "stop", "resume", "logs"}

// SessionLifecycle runs a status, logs, stop or resume action on a session.
// A resume points the session at the process it reached, so the caller can
// register a session that now runs elsewhere.
type SessionLifecycle interface {
	SessionAction(context.Context, *Session, string) (map[string]any, error)
}

type RunStopper interface {
	StopRun(context.Context, *Session) (RunStop, error)
}

// NotStopped names a run outside Agenthail (a terminal, the Codex app) that
// may still be working; neither field set means nothing was running.
// GoalPaused is a goal the stop paused so that no client loading the session
// starts its next turn; resuming the run makes it active again.
// Leftovers are what a stop did with processes the session's commands
// detached, which the run's own stop does not reach.
type RunStop struct {
	Stopped    bool       `json:"stopped"`
	NotStopped string     `json:"notStopped,omitempty"`
	GoalPaused bool       `json:"goalPaused,omitempty"`
	Leftovers  *Leftovers `json:"leftovers,omitempty"`
}

// Leftovers names up to three of the ended processes' command lines.
// Unchecked counts processes that may have been left running but could not
// be checked, so were not ended. Problem says what could not be checked or
// ended; Summary is the sentence the person reads.
type Leftovers struct {
	Ended     int      `json:"ended,omitempty"`
	Commands  []string `json:"commands,omitempty"`
	Unchecked int      `json:"unchecked,omitempty"`
	Problem   string   `json:"problem,omitempty"`
	Summary   string   `json:"summary"`
}
type NativeQueueRequest struct {
	Action   string   `json:"queueAction"`
	Message  string   `json:"message,omitempty"`
	ID       string   `json:"queuedSubmissionId,omitempty"`
	ClientID string   `json:"clientUserMessageId,omitempty"`
	IDs      []string `json:"queuedSubmissionIds,omitempty"`
	Cursor   string   `json:"cursor,omitempty"`
}
type NativeQueuer interface {
	NativeQueue(context.Context, *Session, NativeQueueRequest) (map[string]any, error)
}

// NativeQueueActions holds every native queue action and whether it changes
// the queue; list only reads it.
var NativeQueueActions = map[string]bool{"list": false, "add": true, "update": true, "delete": true, "reorder": true, "start": true}

// StreamKindNativeQueue marks a stream event that says the session's native
// queue changed. It carries nothing else: readers list the queue again.
const StreamKindNativeQueue = "native-queue"

type TranscriptRead struct {
	Path     string
	Identity string
	Offset   int64
}

type transcriptReadsKey struct{}

// WithTranscriptReads asks a stream run with ctx to report how far into its
// transcript it has read. Each report follows the events for everything
// before that point.
func WithTranscriptReads(ctx context.Context, report func(TranscriptRead)) context.Context {
	return context.WithValue(ctx, transcriptReadsKey{}, report)
}

func ReportTranscriptRead(ctx context.Context, read TranscriptRead) {
	if report, ok := ctx.Value(transcriptReadsKey{}).(func(TranscriptRead)); ok {
		report(read)
	}
}
