package registry

import (
	"encoding/json"
	"errors"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
)

const (
	WaitEventPR        = "pr"
	WaitEventRelease   = "release"
	WaitEventTask      = "task"
	WaitEventTurn      = "turn"
	WaitEventCondition = "condition"
	WaitEventTime      = "time"
)

// A WaitEvent holds what end_turn read when it began, so the event is judged against that: the release tag then
// current (Tag), the last turn the session it waits on had completed (CompletedTurn), or the condition's last signal
// (Signaled), which a later one passes. Label names it on the row.
type WaitEvent struct {
	Kind          string    `json:"kind"`
	Label         string    `json:"label"`
	Repo          string    `json:"repo,omitempty"`
	Number        int       `json:"number,omitempty"`
	URL           string    `json:"url,omitempty"`
	Title         string    `json:"title,omitempty"`
	Tag           string    `json:"tag,omitempty"`
	Task          int64     `json:"task,omitempty"`
	Session       string    `json:"session,omitempty"`
	CompletedTurn string    `json:"completedTurn,omitempty"`
	Condition     string    `json:"condition,omitempty"`
	Project       string    `json:"project,omitempty"`
	Signaled      time.Time `json:"signaled,omitzero"`
	At            time.Time `json:"at,omitzero"`
	Deadline      time.Time `json:"deadline"`
}

func (e *WaitEvent) stored() (string, error) {
	if e == nil {
		return "", nil
	}
	raw, err := json.Marshal(e)
	return string(raw), err
}

// FireEventWait ends the event wait of the turn that started at started, once and only while that turn's end still
// stands, and queues its wake under key in the same transaction: a later turn has dropped the wait, and a stop between
// the two loses neither. An empty message ends the wait without a wake; an archived session gets none.
func (r *Registry) FireEventWait(sessionID string, started, at time.Time, message, key string) (bool, error) {
	tx, err := r.db.Begin()
	if err != nil {
		return false, err
	}
	defer tx.Rollback()
	result, err := tx.Exec(`UPDATE turn_ends AS te SET wait_event_fired_at_ms=? WHERE te.session_id=? AND te.started_at_ms=? AND te.wait_event<>'' AND te.wait_event_fired_at_ms=0 AND `+currentTurnEnd,
		at.UnixMilli(), sessionID, started.UnixMilli())
	if err != nil {
		return false, err
	}
	if fired, err := result.RowsAffected(); err != nil || fired != 1 {
		return false, err
	}
	queued := enqueued{}
	if message != "" {
		queued, err = enqueueMessageTx(tx, r.now(), sessionID, message, key, surface.SendOptions{SourceSessionID: surface.SystemSessionID, BusyDelivery: "steer"}, 0, QueueOperationMessage, queueIntent{})
		if errors.Is(err, ErrSessionArchived) {
			message, err = "", nil
		}
		if err != nil {
			return false, err
		}
	}
	if err := tx.Commit(); err != nil {
		return false, err
	}
	r.signalChange(ChangeTurns)
	if message != "" {
		r.signalHeld(queued)
		r.signalChange(ChangeMessages)
		_ = r.RecordHistory(HistoryEntry{Kind: "queued", SessionID: sessionID, SourceSessionID: surface.SystemSessionID, QueueID: queued.ID, Message: message})
	}
	return true, nil
}

// EventWaits are the turn ends that still stand waiting on an event not yet seen.
func (r *Registry) EventWaits() ([]TurnEnd, error) {
	rows, err := r.read.Query(`SELECT ` + turnEndColumns + ` FROM turn_ends te INDEXED BY turn_ends_event_waits WHERE te.wait_event<>'' AND te.wait_event_fired_at_ms=0 AND ` + currentTurnEnd)
	if err != nil {
		return nil, err
	}
	return scanTurnEnds(rows)
}
