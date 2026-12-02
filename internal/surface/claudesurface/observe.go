package claudesurface

import (
	"context"
	"fmt"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/transcript"
)

// Observe reads a session whose process exited as offline, unless no other
// process holds its conversation: then it is at rest, and a message resumes it.
func (c *Claude) Observe(ctx context.Context, sess *surface.Session) (*surface.TurnObservation, error) {
	if sess.PID <= 0 || claudeProcessAlive(sess.PID) {
		observation, phase, err := c.observe(ctx, sess)
		if err == nil {
			c.applyRecordObservation(sess, observation)
			c.applyForeground(ctx, sess, observation, phase)
		}
		return observation, err
	}
	exited := *sess
	exited.Status = surface.StatusOffline
	observation, _, err := c.observe(ctx, &exited)
	if err == nil && c.atRest(ctx, sess) {
		observation.Status = surface.StatusIdle
		observation.ActiveTurnID = ""
	}
	return observation, err
}

// applyRecordObservation makes the live process's own session record decide
// busy or idle; the transcript still supplies turn and reply evidence, and
// observe supplies what a waiting record waits on.
func (c *Claude) applyRecordObservation(sess *surface.Session, observation *surface.TurnObservation) {
	record, live := c.liveRecord(*sess)
	if !live {
		// With no pid and no record, nothing runs the turn the transcript
		// leaves open.
		if observation.Activity != nil && sess.PID <= 0 && !claudeHosted(sess) {
			observation.Activity.NoProcess = true
		}
		return
	}
	status := claudePeerStatus(record)
	if status == surface.StatusUnknown {
		return
	}
	observation.Status = status
	if status != surface.StatusBusy {
		observation.ActiveTurnID = ""
		observation.WaitingOn = nil
		observation.Activity = nil
		return
	}
	if ended := observation.Ended; ended != nil && observation.WaitingOn == nil {
		finishing := *ended
		finishing.Finishing(time.Now())
		observation.Activity = &finishing
		return
	}
	if changed, ok := record["statusUpdatedAt"].(float64); ok && observation.Activity != nil {
		if at := time.UnixMilli(int64(changed)); at.After(observation.Activity.LastProgressAt) {
			observation.Activity.LastProgressAt = at
		}
	}
}

// claudeTurnPhase is where the transcript's newest turn stands: still
// running, written to its end_turn block but not yet ended, or ended.
type claudeTurnPhase int

const (
	claudeTurnNone claudeTurnPhase = iota
	claudeTurnOpen
	claudeTurnClosing
	claudeTurnDone
)

// applyForeground makes a session whose turn has ended idle whatever its
// process says. Claude 2.1.325 stays busy, and its record says so, while a
// background agent runs after its turn, yet takes a message then at once. A
// hosted session's turn is the one its host follows; a terminal session's has
// ended once the transcript ends it. A prompt then comes from the
// background work: the person still answers it, but it holds no turn. A
// dialog is the terminal's own and holds the session whether a turn runs or
// not.
func (c *Claude) applyForeground(ctx context.Context, sess *surface.Session, observation *surface.TurnObservation, phase claudeTurnPhase) {
	if observation.Status != surface.StatusBusy || observation.ActiveTurnID == surface.CompactTurnID || observation.WaitingOn != nil && observation.WaitingOn.Kind == surface.WaitingDialog {
		return
	}
	if claudeHosted(sess) {
		listed, ok := c.host.session(ctx, sess.ID, sess.PID)
		if !ok || listed.Turn != "ended" || listed.State != "idle" || phase == claudeTurnOpen {
			return
		}
	} else if phase != claudeTurnDone {
		return
	}
	observation.Status = surface.StatusIdle
	observation.ActiveTurnID = ""
	observation.Activity = nil
	if observation.WaitingOn != nil {
		background := *observation.WaitingOn
		background.Background = true
		observation.WaitingOn = &background
	}
}

// claudeTurnActivity reads an open turn's start, its newest record and the
// tool call it started last that has no result yet.
func claudeTurnActivity(turn claudeTurn) *surface.Activity {
	activity := &surface.Activity{BusySince: turn.StartedAt, LastProgressAt: turn.LastAt}
	if activity.LastProgressAt.IsZero() {
		activity.LastProgressAt = turn.StartedAt
	}
	if count := len(turn.Tools); count > 0 {
		call := turn.Tools[count-1]
		activity.Tool = &surface.RunningTool{Name: call.Name, StartedAt: call.StartedAt}
	}
	return activity
}

func claudeTurnLastRecord(turn claudeTurn) time.Time {
	if turn.LastAt.After(turn.StartedAt) {
		return turn.LastAt
	}
	return turn.StartedAt
}

// observe reads the turn from the transcript and what it waits on from the
// process record, or for a session the host runs, from the host, which holds
// its open requests. Claude writes a pending tool call to the transcript only
// once it resolves, so those are the one place a question, a plan approval or
// a permission prompt shows while it is open.
func (c *Claude) observe(ctx context.Context, sess *surface.Session) (*surface.TurnObservation, claudeTurnPhase, error) {
	observation, phase, err := c.observeTurn(ctx, sess)
	if err != nil {
		return nil, phase, err
	}
	waiting := c.prompts.answeredWait(sess.ID, c.recordWaiting(sess))
	if held := c.prompts.waiting(sess.ID); held != nil {
		waiting = held
	}
	if claudeHosted(sess) {
		var known bool
		waiting, known = c.hostWaiting(ctx, sess)
		observation.WaitingUnknown = !known
	}
	if observation.UsageLimit != nil && waiting != nil && !waiting.Answerable {
		waiting = nil
	}
	if waiting != nil && observation.Status != surface.StatusOffline {
		observation.Status = surface.StatusBusy
		observation.WaitingOn = waiting
		observation.Activity = nil
	}
	if observation.Status != surface.StatusOffline {
		observation.BackgroundTasks = c.claudeBackground(ctx, sess)
	}
	return observation, phase, nil
}

// recordWaiting reads what the session's live process reports it is waiting
// on: "status":"waiting" with the waitingFor Claude classes itself. Its
// permission prompts, sandbox, worker and goal requests ask for approval;
// "input needed" (AskUserQuestion, an MCP server's question) is a question;
// "dialog open" is a panel only its terminal can settle. statusUpdatedAt is
// when it started waiting, so it names one question.
func (c *Claude) recordWaiting(sess *surface.Session) *surface.Waiting {
	record, live := c.liveRecord(*sess)
	if !live || transcript.String(record, "status") != "waiting" {
		return nil
	}
	kind := claudeWaitingKind(transcript.String(record, "waitingFor"))
	since, _ := record["statusUpdatedAt"].(float64)
	waiting := &surface.Waiting{Kind: kind, ID: fmt.Sprintf("%s:%s:%d", sess.ID, kind, int64(since))}
	if since > 0 {
		waiting.Since = time.UnixMilli(int64(since)).UTC()
	}
	return waiting
}

func claudeWaitingKind(waitingFor string) surface.WaitingKind {
	switch waitingFor {
	case "input needed":
		return surface.WaitingQuestion
	case "dialog open":
		return surface.WaitingDialog
	default:
		return surface.WaitingApproval
	}
}

func (c *Claude) observeTurn(ctx context.Context, sess *surface.Session) (*surface.TurnObservation, claudeTurnPhase, error) {
	select {
	case <-ctx.Done():
		return nil, claudeTurnNone, ctx.Err()
	default:
	}
	path := sess.Transcript
	if path == "" {
		path = c.transcriptPath(sess)
	}
	observation := &surface.TurnObservation{Status: claudeStatus(sess.Status)}
	if path == "" || !transcript.FileExists(path) {
		if observation.Status != surface.StatusOffline {
			observation.Status = surface.StatusUnknown
		}
		return observation, claudeTurnNone, nil
	}
	state, err := c.observeTranscript(ctx, path, sess)
	if err != nil {
		return nil, claudeTurnNone, err
	}
	observation.Plan = state.tasks.plan
	observation.PeerHolds = state.peerHolds
	compactPending := state.compactPending()
	if !state.hasCurrent {
		transcriptCanSetReady := observation.Status != surface.StatusOffline || claudeProcessAlive(sess.PID)
		if compactPending && transcriptCanSetReady {
			observation.Status = surface.StatusBusy
			observation.ActiveTurnID = surface.CompactTurnID
		} else if observation.Status != surface.StatusBusy && observation.Status != surface.StatusOffline {
			observation.Status = surface.StatusUnknown
		}
		return observation, claudeTurnNone, nil
	}
	last := state.current
	transcriptCanSetReady := observation.Status != surface.StatusOffline || claudeProcessAlive(sess.PID)
	if !last.Done && !last.Interrupted && transcriptCanSetReady {
		observation.Status = surface.StatusBusy
		observation.ActiveTurnID = last.UserID
		observation.Activity = claudeTurnActivity(last)
	} else if (last.Done || last.Interrupted) && transcriptCanSetReady && !claudeBridgeActivityAfterTerminal(sess, last) {
		observation.Status = surface.StatusIdle
	}
	if compactPending && transcriptCanSetReady {
		observation.Status = surface.StatusBusy
		observation.ActiveTurnID = surface.CompactTurnID
	}
	if (last.Done || last.Closing) && !last.Interrupted && last.APIError == "" && !last.TerminalAt.IsZero() && !compactPending {
		ended := claudeTurnActivity(last)
		ended.Tool, ended.LastProgressAt, ended.EndedAt = nil, last.TerminalAt, last.TerminalAt
		observation.Ended = ended
	}
	if last.Interrupted && !last.Done {
		observation.TerminalTurnID, observation.TerminalError, observation.TerminalAt = last.UserID, "turn interrupted", last.TerminalAt
	} else if !last.Done && !last.Closing && c.settledAfter(sess, claudeTurnLastRecord(last)) {
		// Claude writes no assistant record for a reply that stays empty after its retry.
		observation.TerminalTurnID, observation.TerminalAt = last.UserID, claudeTurnLastRecord(last)
	}
	if state.hasCompleted && state.completed.MessageID != "" {
		observation.CompletedTurnID = state.completed.MessageID
		observation.CompletedAt = state.completed.TerminalAt
		observation.InputTurnIDs = state.completed.Inputs
		observation.Reply = &surface.ReplyResult{Text: state.completed.Assistant, UserText: state.completed.User, Done: true, Error: claudeTurnError(state.completed)}
	}
	if last.Done && last.UsageLimited && (last.UsageResetsAt.IsZero() || time.Now().Before(last.UsageResetsAt)) {
		observation.UsageLimit = &surface.UsageLimit{ResetsAt: last.UsageResetsAt}
	}
	observation.UsageAccount = claudeTranscriptRoot(path)
	switch {
	case last.Done && last.UsageLimited:
		observation.LimitStop = &surface.LimitStop{TurnID: last.UserID, RefusedAt: last.TerminalAt, ResetsAt: last.UsageResetsAt}
	case last.Done && last.APIError != "":
		observation.TurnStop = &surface.TurnStop{TurnID: last.UserID, At: last.TerminalAt, Reason: claudeTurnError(last), Refused: last.Refused}
	case last.Done && !last.Interrupted:
		observation.SettledAt = last.TerminalAt
	}
	phase := claudeTurnOpen
	switch {
	case last.Done && !claudeBridgeActivityAfterTerminal(sess, last):
		phase = claudeTurnDone
	case last.Closing || last.Interrupted:
		phase = claudeTurnClosing
	}
	return observation, phase, nil
}

func claudeBridgeActivityAfterTerminal(sess *surface.Session, turn claudeTurn) bool {
	if claudeStatus(sess.Status) != surface.StatusBusy || sess.LastActive.IsZero() {
		return false
	}
	if turn.TerminalAt.IsZero() {
		return true
	}
	return sess.LastActive.After(turn.TerminalAt.Add(100 * time.Millisecond))
}
