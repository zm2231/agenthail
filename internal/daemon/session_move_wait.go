package daemon

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"strings"
	"time"

	"github.com/google/uuid"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

const (
	defaultMoveWait = 24 * time.Hour
	// waitingMoveFinalWait absorbs a turn that starts between the idle check
	// and the move, so a race does not send the move back to waiting.
	waitingMoveFinalWait = 10 * time.Second
	waitingMovePollEvery = 2 * time.Second
)

// waitingMoveRequest is stored as the manifest of a waiting move's record.
type waitingMoveRequest struct {
	Host         string    `json:"host,omitempty"`
	Root         string    `json:"root,omitempty"`
	StopTerminal bool      `json:"stopTerminal,omitempty"`
	Deadline     time.Time `json:"deadline"`
}

func waitingRequestOf(move registry.SessionMove) (waitingMoveRequest, error) {
	var request waitingMoveRequest
	if err := json.Unmarshal(move.Manifest, &request); err != nil {
		return waitingMoveRequest{}, fmt.Errorf("move %s: read its request: %w", move.ID, err)
	}
	return request, nil
}

func (r waitingMoveRequest) where() string {
	where := r.Host
	if r.Root != "" {
		where = strings.TrimPrefix(where+" account "+r.Root, " ")
	}
	return where
}

// queueMove records a move its session is too busy for and starts waiting
// for it. The record holds nothing, so the session's turns, sends and
// background tasks carry on until it is idle.
func (d *Daemon) queueMove(request sessionMoveRequest, busy string) (registry.SessionMove, error) {
	wait := defaultMoveWait
	if request.WaitSeconds > 0 {
		wait = time.Duration(request.WaitSeconds) * time.Second
	}
	waiting := waitingMoveRequest{Host: request.Host, Root: request.Root, StopTerminal: request.StopTerminal, Deadline: time.Now().Add(wait).UTC()}
	encoded, err := json.Marshal(waiting)
	if err != nil {
		return registry.SessionMove{}, err
	}
	peer := d.hostIdentity().ID
	if request.Host != "" {
		host, _ := d.pairedHost(request.Host)
		peer = host.record.ID
	}
	id := uuid.NewString()
	if err := d.Registry.QueueMoveOut(id, request.SessionID, peer, encoded, "waiting: "+busy); err != nil {
		var refused registry.WaitingMoveError
		if errors.As(err, &refused) {
			return registry.SessionMove{}, MoveRefusedError{Reason: refused.Error()}
		}
		return registry.SessionMove{}, err
	}
	move, err := d.Registry.SessionMove(id)
	if err != nil {
		return registry.SessionMove{}, err
	}
	d.publishMove(request.SessionID)
	d.log.Printf("move %s of %s to %s waits until it is idle (%s), at most until %s", id, request.SessionID, waiting.where(), busy, waiting.Deadline.Format(time.RFC3339))
	if !d.background.start(func(lifetime context.Context) { d.runWaitingMove(lifetime, move) }) {
		_ = d.setMoveOutState(id, request.SessionID, registry.MoveFailed, "the daemon stopped", registry.MoveWaiting)
		return registry.SessionMove{}, errDaemonStopping
	}
	return move, nil
}

// resumeWaitingMoves needs no recovery, unlike failInterruptedMoves: nothing
// was held for a waiting move.
func (d *Daemon) resumeWaitingMoves() {
	moves, err := d.Registry.SessionMoves(true)
	if err != nil {
		d.log.Printf("session moves: %s", err)
		return
	}
	for _, move := range moves {
		if move.Role == "out" && move.State == registry.MoveWaiting {
			d.background.start(func(lifetime context.Context) { d.runWaitingMove(lifetime, move) })
		}
	}
}

// runWaitingMove runs a waiting move once its session is idle, until the
// move's deadline. A cancel ends the wait; a move that ends without moving
// is recorded as failed, with why, in the move, the log and the session's
// history.
func (d *Daemon) runWaitingMove(lifetime context.Context, move registry.SessionMove) {
	waiting, err := waitingRequestOf(move)
	if err != nil {
		d.endWaitingMove(move, err.Error())
		return
	}
	request := sessionMoveRequest{SessionID: move.Conversation, Host: waiting.Host, Root: waiting.Root, StopTerminal: waiting.StopTerminal, WaitSeconds: int(waitingMoveFinalWait / time.Second), moveID: move.ID}
	run := d.moveSession
	if waiting.Host == "" {
		run = d.moveSessionToRoot
	}
	busy := strings.TrimPrefix(move.Detail, "waiting: ")
	for {
		current, err := d.Registry.SessionMove(move.ID)
		if err != nil || current.State != registry.MoveWaiting {
			return
		}
		if !time.Now().Before(waiting.Deadline) {
			d.endWaitingMove(move, fmt.Sprintf("still busy (%s) when its wait ended", busy))
			return
		}
		if _, err := d.Registry.Session(move.Conversation); errors.Is(err, sql.ErrNoRows) {
			d.endWaitingMove(move, "the session is gone")
			return
		}
		reason, err := d.waitingMoveBusy(lifetime, request)
		if err != nil {
			d.logRuntimeError("move "+move.ID, err)
		}
		if reason == "" && err == nil {
			_, err := run(lifetime, request)
			var stillBusy *surface.AdoptBusyError
			switch {
			case err == nil:
				d.log.Printf("moved %s to %s once it was idle (move %s)", move.Conversation, waiting.where(), move.ID)
				return
			case errors.As(err, &stillBusy):
				reason = stillBusy.Reason
			case lifetime.Err() != nil:
				return
			default:
				d.endWaitingMove(move, err.Error())
				return
			}
		}
		if reason != "" {
			busy = reason
		}
		select {
		case <-lifetime.Done():
			return
		case <-time.After(waitingMovePollEvery):
		}
	}
}

// waitingMoveBusy names what the move still waits for, reading the session
// without holding it. What refuses a move now, such as a delivery in flight
// or a relay behind on its completions, passes, so the move waits it out.
func (d *Daemon) waitingMoveBusy(ctx context.Context, request sessionMoveRequest) (string, error) {
	session, adapter, err := d.movable(request)
	var refused MoveRefusedError
	if errors.As(err, &refused) {
		return refused.Reason, nil
	}
	if err != nil {
		return "", err
	}
	if request.Host != "" {
		host, _ := d.pairedHost(request.Host)
		if state, _ := host.status(); state != hostStateConnected {
			return host.record.Name + " is not connected", nil
		}
	}
	probe, ok := adapter.(surface.MoveBusyProbe)
	if !ok {
		return "", nil
	}
	return probe.MoveBusy(ctx, session)
}

// endWaitingMove changes only a still waiting record: a move that got past
// waiting settles its own. A cancelled move says nothing more.
func (d *Daemon) endWaitingMove(move registry.SessionMove, why string) {
	waiting, _ := waitingRequestOf(move)
	if err := d.setMoveOutState(move.ID, move.Conversation, registry.MoveFailed, why, registry.MoveWaiting); err != nil {
		var conflict registry.MoveConflictError
		if !errors.As(err, &conflict) {
			d.logRuntimeError("move "+move.ID, err)
		}
	}
	if current, err := d.Registry.SessionMove(move.ID); err == nil && current.Detail == moveCancelled {
		return
	}
	d.log.Printf("move %s of %s to %s did not happen: %s", move.ID, move.Conversation, waiting.where(), why)
	_ = d.Registry.RecordHistory(registry.HistoryEntry{Kind: "session-operation", SessionID: move.Conversation, Result: "did not move to " + waiting.where(), Error: why})
}

const moveCancelled = "cancelled"

func (d *Daemon) apiCancelMove(w http.ResponseWriter, r *http.Request) {
	id := r.URL.Query().Get("id")
	move, err := d.Registry.SessionMove(id)
	switch {
	case errors.Is(err, registry.ErrMoveNotFound):
		writeAPIError(w, http.StatusNotFound, "move_not_found", fmt.Sprintf("no move %q", id))
		return
	case err != nil:
		writeAPIError(w, http.StatusInternalServerError, "moves_unavailable", err.Error())
		return
	}
	if move.Role != "out" || move.State != registry.MoveWaiting {
		writeAPIError(w, http.StatusConflict, "move_not_waiting", fmt.Sprintf("move %s is %s; only a waiting move can be cancelled", id, move.State))
		return
	}
	if err := d.setMoveOutState(id, move.Conversation, registry.MoveFailed, moveCancelled, registry.MoveWaiting); err != nil {
		var conflict registry.MoveConflictError
		if errors.As(err, &conflict) {
			writeAPIError(w, http.StatusConflict, "move_not_waiting", fmt.Sprintf("move %s is %s; only a waiting move can be cancelled", id, conflict.State))
			return
		}
		writeAPIError(w, http.StatusInternalServerError, "moves_unavailable", err.Error())
		return
	}
	waiting, _ := waitingRequestOf(move)
	d.log.Printf("move %s of %s to %s cancelled", id, move.Conversation, waiting.where())
	move, _ = d.Registry.SessionMove(id)
	writeDashboardJSON(w, http.StatusOK, map[string]any{"ok": true, "move": move})
}
