package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"time"

	"github.com/google/uuid"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

const rootMoveRecoverTimeout = 30 * time.Second

func (d *Daemon) moveSessionToRoot(ctx context.Context, request sessionMoveRequest) (_ sessionMoveResult, err error) {
	session, err := d.Registry.Session(request.SessionID)
	if err != nil {
		return sessionMoveResult{}, MoveRefusedError{Reason: fmt.Sprintf("session %s not found", request.SessionID)}
	}
	read := *session
	defer func() {
		if err == nil {
			d.dropUnroutedAccountPin(session.ID)
		}
	}()
	if reason, err := d.Registry.SessionMoveRefusal(session.ID, false); err != nil {
		return sessionMoveResult{}, err
	} else if reason != "" {
		return sessionMoveResult{}, MoveRefusedError{Reason: fmt.Sprintf("session %s cannot move: %s", session.ID, reason)}
	}
	adapter, err := d.adapters().For(session)
	if err != nil {
		return sessionMoveResult{}, err
	}
	mover, movable := adapter.(surface.SessionMover)
	rootMover, rootMovable := adapter.(surface.RootMover)
	if !movable || !rootMovable {
		return sessionMoveResult{}, MoveRefusedError{Reason: fmt.Sprintf("%s sessions cannot move between accounts", session.Surface)}
	}
	d.moveHolds.hold(session.ID, session.Surface)
	defer d.moveHolds.end(session.ID)
	out, err := mover.PrepareMove(ctx, session, surface.AdoptRequest{StopTerminal: request.StopTerminal, Wait: time.Duration(request.WaitSeconds) * time.Second})
	if err != nil {
		return sessionMoveResult{}, err
	}
	moveID := uuid.NewString()
	defer func() {
		out.Release()
		if err != nil && out.Restart != nil && d.moveLeftSessionHere(moveID) {
			err = d.restartAfterFailedMove(ctx, session, out.Restart, err)
		}
	}()
	alias, _ := d.Registry.ReverseAlias(session.ID)
	self := d.hostIdentity().ID
	manifest := moveManifest{ID: moveID, Conversation: session.ID, SourceHost: self, Surface: session.Surface, Alias: alias, Title: out.Title, Model: out.Model, PermissionMode: out.PermissionMode, Size: out.Size, SHA256: out.SHA256, PartsSize: out.PartsSize, Root: request.Root}
	encoded, err := json.Marshal(manifest)
	if err != nil {
		return sessionMoveResult{}, err
	}
	release, _ := claimMove(manifest.ID)
	defer release()
	if err := d.Registry.BeginMoveOut(manifest.ID, session.ID, self, encoded, registry.MoveCarry{}, self); err != nil {
		return sessionMoveResult{}, MoveRefusedError{Reason: err.Error()}
	}
	d.publishMove(session.ID)
	result := sessionMoveResult{Host: d.localHost(), Stopped: out.Stopped, Alias: alias, Root: request.Root}
	resumed, err := rootMover.MoveToRoot(ctx, out, manifest.ID, request.Root)
	switch {
	case errors.Is(err, surface.ErrRootMoveUnsettled):
		result.Move, _ = d.Registry.SessionMove(manifest.ID)
		return result, fmt.Errorf("move %s of %s is unsettled; it settles when the daemon next starts: %w", manifest.ID, session.ID, err)
	case err != nil && !errors.Is(err, surface.ErrMoveInPlaced):
		_ = d.setMoveOutState(manifest.ID, session.ID, registry.MoveFailed, err.Error(), registry.MovePreparing)
		d.restartMovedJournal(manifest.ID, session.ID, nil)
		result.Move, _ = d.Registry.SessionMove(manifest.ID)
		return result, MoveRefusedError{Reason: fmt.Sprintf("session %s did not move to %s: %s", session.ID, request.Root, err)}
	}
	d.moveHolds.restartedAt(session.ID, time.Now())
	detail := ""
	if err != nil {
		detail = "its resume under the new account is unconfirmed: " + err.Error()
	}
	moved := ""
	if resumed != nil {
		moved = resumed.Transcript
	}
	d.followMovedRelaySource(read.Transcript, moved, request.Root)
	if err := d.setMoveOutState(manifest.ID, session.ID, registry.MoveDone, detail, registry.MovePreparing); err != nil {
		return result, err
	}
	d.restartMovedJournal(manifest.ID, session.ID, func() error {
		if resumed == nil {
			return nil
		}
		return d.Registry.RecordLearnedSession(&read, *resumed)
	})
	_ = d.Registry.RecordHistory(registry.HistoryEntry{Kind: "session-operation", SessionID: session.ID, Result: "moved to account " + request.Root})
	d.releaseMovedLimitStop(session.ID)
	d.settledRootMove()
	result.Move, _ = d.Registry.SessionMove(manifest.ID)
	return result, nil
}

func localRootMove(move registry.SessionMove) (moveManifest, bool) {
	var manifest moveManifest
	if json.Unmarshal(move.Manifest, &manifest) != nil {
		return manifest, false
	}
	return manifest, manifest.Root != "" && move.PeerHost == manifest.SourceHost
}

func (d *Daemon) recoverRootMove(move registry.SessionMove, manifest moveManifest) {
	mover, ok := d.adapters().ForSurface(manifest.Surface).(surface.RootMover)
	if !ok {
		_ = d.setMoveOutState(move.ID, move.Conversation, registry.MoveFailed, "no adapter can settle the move", registry.MovePreparing)
		return
	}
	ctx, cancel := context.WithTimeout(context.Background(), rootMoveRecoverTimeout)
	defer cancel()
	moved, err := mover.RecoverRootMove(ctx, move.Conversation, move.ID, manifest.Root)
	if err != nil {
		d.log.Printf("move %s: %s", move.ID, err)
		return
	}
	state, detail := registry.MoveFailed, "the daemon stopped before the move finished"
	if moved {
		state, detail = registry.MoveDone, "the daemon stopped during the move; it finished when the daemon started"
		if session, err := d.Registry.Session(move.Conversation); err == nil {
			d.followMovedRelaySource(session.Transcript, "", manifest.Root)
		}
	}
	if err := d.setMoveOutState(move.ID, move.Conversation, state, detail, registry.MovePreparing); err != nil {
		d.log.Printf("move %s: %s", move.ID, err)
	}
	d.settledRootMove()
}

func (d *Daemon) settledRootMove() {
	d.invalidateDashboard()
	d.requestCatalogDiscovery()
}

// followMovedRelaySource keeps relays from a conversation reading it after a
// move renamed its transcript from one config root to another. The move keeps
// the transcript's place under the root, so the new path, when the resume did
// not report it, is the old one under the target root.
func (d *Daemon) followMovedRelaySource(from, to, root string) {
	if from == "" {
		return
	}
	if to == "" {
		home, err := os.UserHomeDir()
		if err != nil {
			d.log.Printf("follow the relays of %s: %s", from, err)
			return
		}
		target, err := surface.ResolveClaudeConfigRoot(home, root)
		if err != nil {
			d.log.Printf("follow the relays of %s: %s", from, err)
			return
		}
		source := filepath.Dir(filepath.Dir(filepath.Dir(from)))
		rel, err := filepath.Rel(source, from)
		if err != nil {
			d.log.Printf("follow the relays of %s: %s", from, err)
			return
		}
		to = filepath.Join(target, rel)
	}
	if err := d.Registry.MoveRelaySource(from, to); err != nil {
		d.log.Printf("follow the relays of %s to %s: %s", from, to, err)
	}
}
