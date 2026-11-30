package registry

import (
	"encoding/json"
	"time"
)

const (
	WaitEventPR      = "pr"
	WaitEventRelease = "release"
	WaitEventTask    = "task"
	WaitEventTurn    = "turn"
)

// A WaitEvent holds what end_turn read when it began, so the event is judged against that: the release tag then
// current (Tag), or the last turn the session it waits on had completed (CompletedTurn). Label names it on the row.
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
	Deadline      time.Time `json:"deadline"`
}

func (e *WaitEvent) stored() (string, error) {
	if e == nil {
		return "", nil
	}
	raw, err := json.Marshal(e)
	return string(raw), err
}

// FireEventWait marks the event wait of the turn that started at started as over, once, while that turn's end still
// stands: a later turn has dropped the wait.
func (r *Registry) FireEventWait(sessionID string, started, at time.Time) (bool, error) {
	result, err := r.db.Exec(`UPDATE turn_ends SET wait_event_fired_at_ms=? WHERE session_id=? AND started_at_ms=? AND wait_event<>'' AND wait_event_fired_at_ms=0`,
		at.UnixMilli(), sessionID, started.UnixMilli())
	if err != nil {
		return false, err
	}
	fired, err := result.RowsAffected()
	if err != nil || fired != 1 {
		return false, err
	}
	r.signalChange(ChangeTurns)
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
