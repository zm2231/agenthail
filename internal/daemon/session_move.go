package daemon

import (
	"bytes"
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"os"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/google/uuid"
	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/projectresolve"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

// moveManifest is what a source declares about a moving conversation before
// any of its files leave. The target keeps it and holds the files it then
// receives to it.
type moveManifest struct {
	ID             string              `json:"id"`
	Conversation   string              `json:"conversation"`
	SourceHost     string              `json:"sourceHost"`
	Surface        surface.SurfaceKind `json:"surface"`
	Checkout       moveCheckout        `json:"checkout"`
	Alias          string              `json:"alias,omitempty"`
	PinnedAt       time.Time           `json:"pinnedAt,omitzero"`
	Title          string              `json:"title,omitempty"`
	Model          string              `json:"model,omitempty"`
	PermissionMode string              `json:"permissionMode,omitempty"`
	Size           int64               `json:"size"`
	SHA256         string              `json:"sha256"`
	PartsSize      int64               `json:"partsSize"`
	State          json.RawMessage     `json:"state,omitempty"`
	Root           string              `json:"root,omitempty"`
	Origin         *moveOrigin         `json:"origin,omitempty"`
	registry.MoveCarry
	ClaudeProject *moveClaudeProject `json:"claudeProject,omitempty"`
	Account       *moveAccount       `json:"account,omitempty"`
	HandoverSeq   uint64             `json:"handoverSeq,omitempty"`
	Handovers     []hosts.Handover   `json:"handovers,omitempty"`
}

// moveClaudeProject is the project's Claude settings a moving conversation
// takes along, and the MCP servers that go without their credentials.
type moveClaudeProject struct {
	Settings           json.RawMessage `json:"settings"`
	WithoutCredentials []string        `json:"withoutCredentials,omitempty"`
}

// A target names a kind in its prepare answer when it takes it over.
type moveCarry struct {
	kind     string
	refusal  string
	declared func(moveManifest) bool
}

var moveCarries = []moveCarry{
	{"relays", "it cannot take over the relays from a moved session", func(m moveManifest) bool { return len(m.Relays) > 0 }},
	{"channels", "it cannot take over the channels of a moved session", func(m moveManifest) bool { return len(m.Channels) > 0 }},
	{"claude-project", "it cannot take the project's Claude settings", func(m moveManifest) bool { return m.ClaudeProject != nil }},
	{"coordinator", "it cannot take over the coordinator role of a moved session", func(m moveManifest) bool { return m.Coordinator != nil }},
}

func moveCarryKinds() []string {
	kinds := make([]string, 0, len(moveCarries))
	for _, carry := range moveCarries {
		kinds = append(kinds, carry.kind)
	}
	return kinds
}

func missingCarry(manifest moveManifest, carries []string) string {
	for _, carry := range moveCarries {
		if carry.declared(manifest) && !slices.Contains(carries, carry.kind) {
			return carry.refusal
		}
	}
	return ""
}

// moveOrigin is who started a moving session, named by the host that owns
// the creator so the target can find it among its own and mirrored sessions.
type moveOrigin struct {
	Via         registry.OriginVia `json:"via"`
	CreatorHost string             `json:"creatorHost,omitempty"`
	Creator     string             `json:"creator,omitempty"`
	CreatorName string             `json:"creatorName,omitempty"`
}

type moveStatus struct {
	State   string           `json:"state"`
	Detail  string           `json:"detail,omitempty"`
	Cwd     string           `json:"cwd,omitempty"`
	Session *surface.Session `json:"session,omitempty"`
	Root    string           `json:"root,omitempty"`
	Carries []string         `json:"carries,omitempty"`
	Listed  *bool            `json:"listed,omitempty"`

	DroppedRelays []registry.DroppedRelay `json:"droppedRelays,omitempty"`
}

const (
	moveNoRecord        = "none"
	moveTransferTimeout = 6 * time.Hour
	// movePrepareTimeout outlasts the fetch a target may run to prepare.
	movePrepareTimeout = moveGitTimeout + 30*time.Second
)

// movesInFlight keeps one daemon goroutine at a time driving a move.
var movesInFlight sync.Map

// moveClaim is one goroutine's hold on a move. awaited is set by the one
// goroutine that settles the move once the hold ends.
type moveClaim struct {
	released chan struct{}
	awaited  atomic.Bool
}

// claimMove gives the move to the caller, or, when another goroutine drives
// it, returns a nil release and that goroutine's claim.
func claimMove(id string) (release func(), holder *moveClaim) {
	claim := &moveClaim{released: make(chan struct{})}
	if actual, busy := movesInFlight.LoadOrStore(id, claim); busy {
		return nil, actual.(*moveClaim)
	}
	return sync.OnceFunc(func() {
		movesInFlight.Delete(id)
		close(claim.released)
	}), nil
}

type sessionMoveRequest struct {
	SessionID    string `json:"sessionId"`
	Host         string `json:"host"`
	StopTerminal bool   `json:"stopTerminal,omitempty"`
	WaitSeconds  int    `json:"waitSeconds,omitempty"`
	Root         string `json:"root,omitempty"`
	// FromItself is a move the session asked for in its own turn. That turn
	// lasts until the request answers, so the move cannot run before the
	// answer: it is answered at once and runs once the turn ends.
	FromItself bool `json:"fromItself,omitempty"`
}

const selfMoveWait = 30 * time.Minute

type sessionMoveResult struct {
	Move                         registry.SessionMove    `json:"move"`
	Host                         dashboardHost           `json:"host"`
	Stopped                      string                  `json:"stopped,omitempty"`
	Alias                        string                  `json:"alias,omitempty"`
	Root                         string                  `json:"root,omitempty"`
	MCPServersWithoutCredentials []string                `json:"mcpServersWithoutCredentials,omitempty"`
	DroppedRelays                []registry.DroppedRelay `json:"droppedRelays,omitempty"`
}

// MoveRefusedError is a move that did not happen and left the session here.
type MoveRefusedError struct{ Reason string }

func (e MoveRefusedError) Error() string { return e.Reason }

func moveConsentQuestion(consent *surface.AdoptConsentError) string {
	return consent.Holder() + " Stop it and move the conversation?"
}

// MoveUnknownError is a move whose outcome this daemon cannot settle yet.
// The session has no writer until the target answers; recovery asks it each
// time the host reconnects.
type MoveUnknownError struct {
	MoveID string
	Err    error
}

func (e MoveUnknownError) Error() string {
	return fmt.Sprintf("move %s is unresolved: %s; it settles when the host answers", e.MoveID, e.Err)
}

func (e MoveUnknownError) Unwrap() error { return e.Err }

// moveSession moves an idle local session to a paired host. It is the only
// driver of the move: the target only answers it.
func (d *Daemon) moveSession(ctx context.Context, request sessionMoveRequest) (result sessionMoveResult, err error) {
	session, adapter, err := d.movable(request)
	if err != nil {
		return sessionMoveResult{}, err
	}
	mover := adapter.(surface.SessionMover)
	host, _ := d.pairedHost(request.Host)
	if state, detail := host.status(); state != hostStateConnected {
		return sessionMoveResult{}, MoveRefusedError{Reason: hostUnavailableReason(host.record.Name, state, detail)}
	}
	moveID := uuid.NewString()
	if err := d.checkMoveOnHost(ctx, host, mover, moveID, session, request.Root); err != nil {
		return sessionMoveResult{}, err
	}
	d.moveHolds.hold(session.ID, session.Surface)
	defer d.moveHolds.end(session.ID)
	out, err := mover.PrepareMove(ctx, session, surface.AdoptRequest{StopTerminal: request.StopTerminal, Wait: time.Duration(request.WaitSeconds) * time.Second})
	var refusal surface.MoveRefusal
	if errors.As(err, &refusal) {
		return sessionMoveResult{}, MoveRefusedError{Reason: fmt.Sprintf("session %s cannot move: %s", session.ID, refusal.Reason)}
	}
	if err != nil {
		return sessionMoveResult{}, err
	}
	defer func() {
		out.Release()
		if err != nil && out.Restart != nil && d.moveLeftSessionHere(moveID) {
			err = d.restartAfterFailedMove(ctx, session, out.Restart, err)
		}
	}()
	if err := d.forwardRelaysBeforeMove(ctx, adapter, session); err != nil {
		return sessionMoveResult{}, MoveRefusedError{Reason: fmt.Sprintf("session %s cannot move: %s", session.ID, err)}
	}
	checkout, err := sourceCheckout(ctx, out.Cwd)
	if err != nil {
		return sessionMoveResult{}, MoveRefusedError{Reason: err.Error()}
	}
	alias, _ := d.Registry.ReverseAlias(session.ID)
	origin, err := d.outgoingOrigin(session.ID)
	if err != nil {
		return sessionMoveResult{}, err
	}
	pinnedAt, err := d.Registry.SessionPinnedAt(session.ID)
	if err != nil {
		return sessionMoveResult{}, err
	}
	carry, err := d.Registry.MoveCarry(session.ID, d.hostIdentity().ID)
	if err != nil {
		return sessionMoveResult{}, err
	}
	handovers, err := d.Registry.HandoverSeq(session.ID)
	if err != nil {
		return sessionMoveResult{}, err
	}
	chain, err := d.Registry.ServedHandovers(session.ID)
	if err != nil {
		return sessionMoveResult{}, err
	}
	manifest := moveManifest{HandoverSeq: handovers + 1, Handovers: hosts.TrimHandovers(chain), ID: moveID, Conversation: session.ID, SourceHost: d.hostIdentity().ID, Surface: session.Surface, Checkout: checkout, Alias: alias, PinnedAt: pinnedAt, Title: out.Title, Model: out.Model, PermissionMode: out.PermissionMode, Size: out.Size, SHA256: out.SHA256, PartsSize: out.PartsSize, State: out.State, Root: request.Root, Origin: origin, MoveCarry: carry}
	if len(out.ProjectSettings) > 0 {
		manifest.ClaudeProject = &moveClaudeProject{Settings: out.ProjectSettings, WithoutCredentials: out.SettingsWithoutCredentials}
	}
	if manifest.Account, err = d.movingAccount(session.ID); err != nil {
		return sessionMoveResult{}, err
	}
	encoded, err := json.Marshal(manifest)
	if err != nil {
		return sessionMoveResult{}, err
	}
	if len(encoded) > apiRequestBodyLimit {
		return sessionMoveResult{}, MoveRefusedError{Reason: fmt.Sprintf("session %s cannot move: its declaration, with its relays and project settings, is %d KiB and a host reads at most %d KiB", session.ID, (len(encoded)+1023)/1024, apiRequestBodyLimit/1024)}
	}
	release, _ := claimMove(manifest.ID)
	defer release()
	if err := d.Registry.BeginMoveOut(manifest.ID, session.ID, host.record.ID, encoded, carry, d.hostIdentity().ID); err != nil {
		return sessionMoveResult{}, MoveRefusedError{Reason: err.Error()}
	}
	d.publishMove(session.ID)
	result = sessionMoveResult{Host: host.ref(), Stopped: out.Stopped, Alias: alias}
	if manifest.ClaudeProject != nil {
		result.MCPServersWithoutCredentials = manifest.ClaudeProject.WithoutCredentials
	}
	if err := d.prepareMoveOnHost(ctx, host, manifest); err != nil {
		_ = d.setMoveOutState(manifest.ID, session.ID, registry.MoveFailed, err.Error(), registry.MovePreparing)
		result.Move, _ = d.Registry.SessionMove(manifest.ID)
		return result, MoveRefusedError{Reason: fmt.Sprintf("%s did not accept the move: %s", host.record.Name, err)}
	}
	// The files leave the folders the runtime reads while the hold is still
	// on, so a sent move's conversation is out of reach of every local
	// resume, even after a crash ends the hold.
	if err := mover.ArchiveMove(session.ID, manifest.ID); err != nil {
		cause := fmt.Errorf("archive the conversation: %w", err)
		if restoreErr := d.restoreMoveOut(mover, manifest.ID, session.ID, cause.Error()); restoreErr != nil {
			return result, restoreErr
		}
		result.Move, _ = d.Registry.SessionMove(manifest.ID)
		return result, MoveRefusedError{Reason: cause.Error()}
	}
	if err := d.setMoveOutState(manifest.ID, session.ID, registry.MoveSent, "", registry.MovePreparing); err != nil {
		return result, err
	}
	result.DroppedRelays, err = d.settleMoveOut(ctx, host, mover, manifest.ID, session.ID)
	result.Move, _ = d.Registry.SessionMove(manifest.ID)
	return result, err
}

// checkMoveOnHost asks the target whether it would take the session, before
// anything here stops it or records the move. What only the stopped
// conversation tells, its size and project settings, the target checks again
// at prepare.
func (d *Daemon) checkMoveOnHost(ctx context.Context, host *pairedHost, mover surface.SessionMover, moveID string, session *surface.Session, root string) error {
	cwd, err := mover.MoveCwd(ctx, session)
	if err != nil {
		return MoveRefusedError{Reason: fmt.Sprintf("session %s cannot move: %s", session.ID, err)}
	}
	checkout, err := sourceCheckout(ctx, cwd)
	if err != nil {
		return MoveRefusedError{Reason: err.Error()}
	}
	alias, _ := d.Registry.ReverseAlias(session.ID)
	carry, err := d.Registry.MoveCarry(session.ID, d.hostIdentity().ID)
	if err != nil {
		return err
	}
	manifest := moveManifest{ID: moveID, Conversation: session.ID, SourceHost: d.hostIdentity().ID, Surface: session.Surface, Checkout: checkout, Alias: alias, Root: root, MoveCarry: carry}
	err = d.askMoveHost(ctx, host, "/api/v1/session-move/check", manifest)
	if errors.Is(err, errMoveHostUnaware) {
		// A host on an older release has no check; its prepare refuses
		// instead, and the restart after a failed move covers the stop.
		return nil
	}
	if err != nil {
		return MoveRefusedError{Reason: fmt.Sprintf("%s did not accept the move: %s", host.record.Name, err)}
	}
	return nil
}

func (d *Daemon) prepareMoveOnHost(ctx context.Context, host *pairedHost, manifest moveManifest) error {
	err := d.askMoveHost(ctx, host, "/api/v1/session-move/prepare", manifest)
	if errors.Is(err, errMoveHostUnaware) {
		return fmt.Errorf("update Agenthail on %s; it cannot take moved sessions", host.record.Name)
	}
	return err
}

var errMoveHostUnaware = errors.New("the host does not serve this move request")

// askMoveHost sends the manifest to a check or prepare of the target and
// reads whether it can take everything the move declares.
func (d *Daemon) askMoveHost(ctx context.Context, host *pairedHost, path string, manifest moveManifest) error {
	body, _ := json.Marshal(manifest)
	ctx, cancel := context.WithTimeout(ctx, movePrepareTimeout)
	defer cancel()
	response, err := host.client.Stream(ctx, path, nil, bytes.NewReader(body), http.Header{"Content-Type": []string{"application/json"}})
	if err != nil {
		return err
	}
	answer, err := hosts.ReadResponse(response)
	var status hosts.StatusError
	if errors.As(err, &status) && status.Status == http.StatusNotFound && status.Code == "" {
		return errMoveHostUnaware
	}
	if err != nil {
		return err
	}
	var prepared moveStatus
	decoded := json.Unmarshal(answer, &prepared) == nil
	if manifest.Root != "" && (!decoded || prepared.Root != manifest.Root) {
		return fmt.Errorf("update Agenthail on %s; it cannot place a moved session in a chosen account", host.record.Name)
	}
	if refusal := missingCarry(manifest, prepared.Carries); refusal != "" {
		return fmt.Errorf("update Agenthail on %s; %s", host.record.Name, refusal)
	}
	return nil
}

// moveLeftSessionHere reports whether a move that returned an error left the
// conversation with this host: it was never recorded, or it failed and its
// files are back.
func (d *Daemon) moveLeftSessionHere(moveID string) bool {
	move, err := d.Registry.SessionMove(moveID)
	if errors.Is(err, registry.ErrMoveNotFound) {
		return true
	}
	return err == nil && move.State == registry.MoveFailed
}

// restartAfterFailedMove starts again the process the move's hold stopped,
// so a move that did not happen leaves the session running as it was.
func (d *Daemon) restartAfterFailedMove(ctx context.Context, session *surface.Session, restart func(context.Context) (*surface.Session, error), cause error) error {
	ctx, cancel := context.WithTimeout(context.WithoutCancel(ctx), surfaceOperationTimeout)
	defer cancel()
	addressed := *session
	restarted, err := restart(ctx)
	if err == nil {
		err = d.dispatcher().RegisterReached(&addressed, restarted)
	}
	if err == nil {
		d.moveHolds.restartedAt(session.ID, time.Now())
		d.requestCatalogDiscovery()
		return cause
	}
	d.logRuntimeError("move of "+session.ID, fmt.Errorf("start the session again: %w", err))
	var refused MoveRefusedError
	if errors.As(cause, &refused) {
		return MoveRefusedError{Reason: fmt.Sprintf("%s; starting the session here again failed: %s", refused.Reason, err)}
	}
	return fmt.Errorf("%w; starting the session here again failed: %s", cause, err)
}

// settleMoveOut drives a sent move, whose files are archived, to done or
// failed: it asks the target what it holds and acts on the answer. A move
// whose answer cannot be had stays sent, is marked settling and returns
// MoveUnknownError.
func (d *Daemon) settleMoveOut(ctx context.Context, host *pairedHost, mover surface.SessionMover, moveID, conversation string) (dropped []registry.DroppedRelay, err error) {
	defer func() {
		var unknown MoveUnknownError
		if !errors.As(err, &unknown) {
			return
		}
		if markErr := d.Registry.MarkMoveOutcomeUnknown(moveID, unknown.Err.Error()); markErr != nil {
			d.logRuntimeError("move "+moveID, markErr)
			return
		}
		d.publishMove(conversation)
	}()
	status, err := d.moveStatusOnHost(ctx, host, moveID)
	if err != nil {
		return nil, MoveUnknownError{MoveID: moveID, Err: err}
	}
	switch status.State {
	case registry.MoveResumed:
		return status.DroppedRelays, d.completeMoveOut(ctx, host, moveID)
	case registry.MoveAborted:
		if err := d.restoreMoveOut(mover, moveID, conversation, "the host refused the move"); err != nil {
			return nil, err
		}
		return nil, MoveRefusedError{Reason: fmt.Sprintf("%s refused the move", host.record.Name)}
	case moveNoRecord:
		return nil, d.abandonMoveOut(ctx, host, mover, moveID, conversation, fmt.Errorf("the host has no record of the move"))
	}
	status, err = d.transferMove(ctx, host, mover, moveID, conversation)
	switch {
	case err == nil && status.State == registry.MoveResumed:
		return status.DroppedRelays, d.completeMoveOut(ctx, host, moveID)
	case moveRefusal(err):
		return nil, d.abandonMoveOut(ctx, host, mover, moveID, conversation, err)
	case err != nil:
		return nil, MoveUnknownError{MoveID: moveID, Err: err}
	}
	return nil, MoveUnknownError{MoveID: moveID, Err: fmt.Errorf("the host answered %s", status.State)}
}

// abandonMoveOut ends a move the target has not resumed: once the target
// records it as aborted, so a late copy of the request is refused, the
// conversation's files come back here. A target that cannot be told leaves
// the move unresolved.
func (d *Daemon) abandonMoveOut(ctx context.Context, host *pairedHost, mover surface.SessionMover, moveID, conversation string, cause error) error {
	query := url.Values{"id": []string{moveID}, "conversation": []string{conversation}}
	response, err := host.client.Do(ctx, http.MethodPost, "/api/v1/session-move/abort", query, []byte(`{}`), nil)
	if err == nil {
		var body []byte
		body, err = hosts.ReadResponse(response)
		if err == nil {
			var status moveStatus
			if json.Unmarshal(body, &status) != nil || status.State != registry.MoveAborted {
				err = fmt.Errorf("the host answered %q to the abort", status.State)
			}
		}
	}
	var conflict hosts.StatusError
	if errors.As(err, &conflict) && conflict.Code == "move_resumed" {
		return d.completeMoveOut(ctx, host, moveID)
	}
	if errors.As(err, &conflict) && conflict.Code == "move_running" {
		return MoveUnknownError{MoveID: moveID, Err: fmt.Errorf("%v; the conversation already runs on %s, so the move finishes there", cause, host.record.Name)}
	}
	if err != nil {
		return MoveUnknownError{MoveID: moveID, Err: fmt.Errorf("%v; telling the host to drop it failed: %w", cause, err)}
	}
	if err := d.restoreMoveOut(mover, moveID, conversation, cause.Error()); err != nil {
		return err
	}
	return MoveRefusedError{Reason: fmt.Sprintf("%s did not take the session: %s", host.record.Name, cause)}
}

// moveRefusal reports whether the target refused a transfer before it could
// have started the conversation. Any other failure leaves the outcome
// unknown, and the move is never abandoned on it.
func moveRefusal(err error) bool {
	var status hosts.StatusError
	return errors.As(err, &status) && status.Status == http.StatusConflict && (status.Code == "move_refused" || status.Code == "move_aborted")
}

func (d *Daemon) restoreMoveOut(mover surface.SessionMover, moveID, conversation, detail string) error {
	if err := mover.RestoreMove(conversation, moveID); err != nil {
		return fmt.Errorf("move %s: put the conversation back: %w", moveID, err)
	}
	d.restartMovedJournal(moveID, conversation, nil)
	if err := d.setMoveOutState(moveID, conversation, registry.MoveFailed, detail, registry.MoveSent, registry.MovePreparing); err != nil {
		return err
	}
	d.requestCatalogDiscovery()
	return nil
}

// Every change to a move out goes through here, so no row keeps a move that ended.
func (d *Daemon) setMoveOutState(id, conversation, state, detail string, from ...string) error {
	if err := d.Registry.SetMoveState(id, state, detail, from...); err != nil {
		return err
	}
	d.publishMove(conversation)
	return nil
}

func (d *Daemon) publishMove(conversation string) {
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	d.publishLive(ctx, conversation, 0, func(*surface.Session) {})
}

func (d *Daemon) completeMoveOut(ctx context.Context, host *pairedHost, moveID string) error {
	placeholder, err := d.movedPlaceholder(host, moveID)
	if err != nil {
		return err
	}
	d.catalog.mu.Lock()
	_, err = d.Registry.CompleteMoveOut(moveID, placeholder)
	if err == nil {
		d.publishCommittedHostWriteLocked("move " + moveID)
	}
	d.catalog.mu.Unlock()
	if err != nil {
		return err
	}
	if move, err := d.Registry.SessionMove(moveID); err == nil {
		// The target may have reported the session while it was still local
		// here, which hid its row; it is the session's row now.
		if row, found := host.hiddenRow(move.Conversation); found {
			if err := d.mirrorOrHide(host, row, false); err != nil {
				d.logRuntimeError("move "+moveID+" mirror", err)
			}
		}
		_ = d.Registry.RecordHistory(registry.HistoryEntry{Kind: "session-operation", SessionID: move.Conversation, Result: "moved to " + host.record.Name})
	}
	d.invalidateDashboard()
	d.requestCatalogDiscovery()
	d.wakeWorkClean()
	if move, err := d.Registry.SessionMove(moveID); err == nil {
		d.background.start(func(ctx context.Context) { d.confirmMovedRow(ctx, host, moveID, move.Conversation) })
	}
	d.goHostWork(host, func(ctx context.Context) { d.drainHostDeliveries(ctx, host) })
	d.goHostWork(host, func(ctx context.Context) { d.deliverHandovers(ctx, host) })
	return nil
}

// movedPlaceholder is the row a moved session shows here, as the target's,
// until the target's catalog reports it.
func (d *Daemon) movedPlaceholder(host *pairedHost, moveID string) (registry.MovePlaceholder, error) {
	move, err := d.Registry.SessionMove(moveID)
	if err != nil {
		return registry.MovePlaceholder{}, err
	}
	session, err := d.Registry.Session(move.Conversation)
	if err != nil {
		return registry.MovePlaceholder{}, err
	}
	ref := host.ref()
	reason := fmt.Sprintf("moved to %s; waiting for it to report the session", host.record.Name)
	row := dashboardSession{ID: hosts.Qualify(host.record.ID, session.ID), Surface: session.Surface, RuntimeKind: session.RuntimeKind, Name: session.Name, Status: surface.StatusOffline, Current: true, CurrentReason: surface.PresenceMoving, Listed: true, Host: &ref, UnavailableReason: reason}
	encoded, err := json.Marshal(row)
	if err != nil {
		return registry.MovePlaceholder{}, err
	}
	return registry.MovePlaceholder{EntityID: row.ID, Projection: encoded, UnavailableReason: reason}, nil
}

func (d *Daemon) moveStatusOnHost(ctx context.Context, host *pairedHost, moveID string) (moveStatus, error) {
	var status moveStatus
	err := host.client.GetJSON(ctx, "/api/v1/session-move", url.Values{"id": []string{moveID}}, &status)
	return status, err
}

// transferMove streams the archived conversation to the target, which
// answers once it has resumed it.
func (d *Daemon) transferMove(ctx context.Context, host *pairedHost, mover surface.SessionMover, moveID, conversation string) (moveStatus, error) {
	ctx, cancel := context.WithTimeout(ctx, moveTransferTimeout)
	defer cancel()
	reader, writer := io.Pipe()
	go func() { writer.CloseWithError(mover.WriteMoveArchive(writer, conversation, moveID)) }()
	response, err := host.client.Stream(ctx, "/api/v1/session-move/transfer", url.Values{"id": []string{moveID}}, reader, http.Header{"Content-Type": []string{"application/x-tar"}})
	reader.CloseWithError(errors.New("transfer ended"))
	if err != nil {
		return moveStatus{}, err
	}
	body, err := hosts.ReadResponse(response)
	if err != nil {
		return moveStatus{}, err
	}
	var status moveStatus
	if err := json.Unmarshal(body, &status); err != nil {
		return moveStatus{}, err
	}
	return status, nil
}

// failInterruptedMoves fails every move out a previous daemon left
// preparing. None of its files were sent, so any it archived come back.
func (d *Daemon) failInterruptedMoves() {
	moves, err := d.Registry.SessionMoves(true)
	if err != nil {
		d.log.Printf("session moves: %s", err)
		return
	}
	for _, move := range moves {
		if move.Role != "out" || move.State != registry.MovePreparing {
			continue
		}
		if manifest, local := localRootMove(move); local {
			d.recoverRootMove(move, manifest)
			continue
		}
		mover := d.moverOf(move)
		if mover == nil {
			_ = d.setMoveOutState(move.ID, move.Conversation, registry.MoveFailed, "the daemon stopped before the move was sent", registry.MovePreparing)
			continue
		}
		if err := d.restoreMoveOut(mover, move.ID, move.Conversation, "the daemon stopped before the move was sent"); err != nil {
			d.log.Printf("move %s: %s", move.ID, err)
		}
	}
}

func (d *Daemon) moverOf(move registry.SessionMove) surface.SessionMover {
	var manifest moveManifest
	if json.Unmarshal(move.Manifest, &manifest) != nil {
		return nil
	}
	mover, _ := d.adapters().ForSurface(manifest.Surface).(surface.SessionMover)
	return mover
}

// resumeHostMoves settles each sent move to a host that has just connected.
// A move another goroutine drives, such as the send that started it, is
// settled once that goroutine lets go if it is still sent then: the host
// stays connected, so no later connect would settle it.
func (d *Daemon) resumeHostMoves(ctx context.Context, host *pairedHost) {
	moves, err := d.Registry.SessionMoves(true)
	if err != nil {
		d.logRuntimeError("host "+host.record.Name+" moves", err)
		return
	}
	for _, move := range moves {
		if move.PeerHost != host.record.ID || move.State != registry.MoveSent {
			continue
		}
		release, holder := claimMove(move.ID)
		if release == nil {
			if holder.awaited.CompareAndSwap(false, true) {
				d.background.start(func(lifetime context.Context) { d.resumeHeldMove(lifetime, move.ID, holder) })
			}
			continue
		}
		d.resumeHostMove(ctx, host, move)
		release()
	}
	d.deliverHandovers(ctx, host)
}

// resumeHeldMove waits for holder to let go of the move and settles it if
// it is still sent. It outlives the connection that started it, which a
// repair can replace while the hold lasts, so it settles through the host
// as paired then.
func (d *Daemon) resumeHeldMove(lifetime context.Context, moveID string, holder *moveClaim) {
	var release func()
	for release == nil {
		select {
		case <-holder.released:
		case <-lifetime.Done():
			return
		}
		if release, holder = claimMove(moveID); release == nil && !holder.awaited.CompareAndSwap(false, true) {
			return
		}
	}
	defer release()
	move, err := d.Registry.SessionMove(moveID)
	if err != nil {
		d.logRuntimeError("move "+moveID, err)
		return
	}
	if move.State != registry.MoveSent {
		return
	}
	if host, found := d.pairedHost(move.PeerHost); found {
		d.resumeHostMove(lifetime, host, move)
	}
}

func (d *Daemon) resumeHostMove(ctx context.Context, host *pairedHost, move registry.SessionMove) {
	mover := d.moverOf(move)
	if mover == nil {
		d.logRuntimeError("move "+move.ID, fmt.Errorf("no adapter can move %s", move.Conversation))
		return
	}
	_, err := d.settleMoveOut(ctx, host, mover, move.ID, move.Conversation)
	var refused MoveRefusedError
	if err != nil && !errors.As(err, &refused) {
		d.logRuntimeError("move "+move.ID, err)
	}
}

func (d *Daemon) registerMoveAPI(mux *http.ServeMux, dashboard *dashboardServer) {
	mux.HandleFunc("/api/v1/session-moves", d.apiV1Guard(dashboard, "control", d.apiSessionMovesHandler))
	mux.HandleFunc("/api/v1/session-move", d.apiV1Guard(dashboard, "control", d.hostOnly(d.apiMoveStatusHandler)))
	mux.HandleFunc("/api/v1/session-move/check", d.apiV1Guard(dashboard, "control", d.hostOnly(d.apiMoveCheckHandler)))
	mux.HandleFunc("/api/v1/session-move/prepare", d.apiV1Guard(dashboard, "control", d.hostOnly(d.apiMovePrepareHandler)))
	mux.HandleFunc("/api/v1/session-move/transfer", d.apiV1Guard(dashboard, "control", d.hostOnly(d.apiMoveTransferHandler)))
	mux.HandleFunc("/api/v1/session-move/abort", d.apiV1Guard(dashboard, "control", d.hostOnly(d.apiMoveAbortHandler)))
	mux.HandleFunc("/api/v1/session-move/handover", d.apiV1Guard(dashboard, "control", d.hostOnly(d.apiMoveHandoverHandler)))
	mux.HandleFunc("/api/v1/session-handover", d.apiV1Guard(dashboard, "read", d.hostOnly(d.apiSessionHandoverHandler)))
}

func (d *Daemon) apiSessionMovesHandler(w http.ResponseWriter, r *http.Request) {
	switch r.Method {
	case http.MethodGet:
		moves, err := d.Registry.SessionMoves(r.URL.Query().Get("unfinished") == "1")
		if err != nil {
			writeAPIError(w, http.StatusInternalServerError, "moves_unavailable", err.Error())
			return
		}
		type listedMove struct {
			registry.SessionMove
			PeerHostName string `json:"peerHostName,omitempty"`
			Root         string `json:"root,omitempty"`
		}
		listed := make([]listedMove, 0, len(moves))
		for _, move := range moves {
			view := listedMove{SessionMove: move}
			manifest, local := localRootMove(move)
			view.Root = manifest.Root
			if host, found := d.pairedHost(move.PeerHost); found {
				view.PeerHostName = host.record.Name
			} else if local {
				view.PeerHostName = d.hostIdentity().Name
			}
			listed = append(listed, view)
		}
		writeDashboardJSON(w, http.StatusOK, map[string]any{"moves": listed})
	case http.MethodPost:
		var request sessionMoveRequest
		if err := decodeAPIV1JSON(w, r, &request, false); err != nil {
			writeAPIError(w, http.StatusBadRequest, "invalid_request", err.Error())
			return
		}
		if request.SessionID == "" || request.Host == "" && request.Root == "" {
			writeAPIError(w, http.StatusBadRequest, "invalid_request", "sessionId and a host or root are required")
			return
		}
		if target, found := d.pairedHost(request.Host); request.Host != "" && found {
			if err := d.hostTransit(r.Context(), target); err != nil {
				writeActionResult(w, actionResult{}, err)
				return
			}
		}
		move := d.moveSession
		if request.Host == "" {
			move = d.moveSessionToRoot
		}
		if request.FromItself {
			if _, pending := d.selfMoves.LoadOrStore(request.SessionID, struct{}{}); pending {
				writeMoveError(w, sessionMoveResult{}, MoveRefusedError{Reason: fmt.Sprintf("session %s already has a move waiting for its turn to end", request.SessionID)})
				return
			}
			if _, _, err := d.movable(request); err != nil {
				d.selfMoves.Delete(request.SessionID)
				writeMoveError(w, sessionMoveResult{}, err)
				return
			}
			if request.WaitSeconds == 0 {
				request.WaitSeconds = int(selfMoveWait / time.Second)
			}
			if !d.background.start(func(lifetime context.Context) {
				defer d.selfMoves.Delete(request.SessionID)
				d.moveAfterTurn(lifetime, move, request)
			}) {
				d.selfMoves.Delete(request.SessionID)
				writeAPIError(w, http.StatusServiceUnavailable, "daemon_stopping", "the daemon is stopping")
				return
			}
			writeDashboardJSON(w, http.StatusAccepted, map[string]any{"ok": true, "pending": true})
			return
		}
		result, err := move(context.WithoutCancel(r.Context()), request)
		writeMoveError(w, result, err)
	default:
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use GET or POST for this endpoint.")
	}
}

func writeMoveError(w http.ResponseWriter, result sessionMoveResult, err error) {
	var refused MoveRefusedError
	var unknown MoveUnknownError
	var busy *surface.AdoptBusyError
	var consent *surface.AdoptConsentError
	switch {
	case err == nil:
		writeDashboardJSON(w, http.StatusOK, map[string]any{"ok": true, "result": result})
	case errors.As(err, &unknown):
		writeAPIErrorWith(w, http.StatusAccepted, "move_outcome_unknown", err.Error(), map[string]any{"result": result})
	case errors.As(err, &busy):
		writeAPIErrorWith(w, http.StatusConflict, "move_busy", busy.Error(), map[string]any{"busy": busy.Reason})
	case errors.As(err, &consent):
		writeAPIErrorWith(w, http.StatusConflict, "move_needs_consent", consent.Error(), map[string]any{"question": moveConsentQuestion(consent)})
	case errors.As(err, &refused):
		writeAPIErrorWith(w, http.StatusConflict, "move_refused", err.Error(), map[string]any{"result": result})
	default:
		writeAPIErrorWith(w, http.StatusBadGateway, "move_failed", err.Error(), map[string]any{"result": result})
	}
}

func (d *Daemon) movable(request sessionMoveRequest) (*surface.Session, surface.Surface, error) {
	session, err := d.Registry.Session(request.SessionID)
	if err != nil {
		return nil, nil, MoveRefusedError{Reason: fmt.Sprintf("session %s not found", request.SessionID)}
	}
	if reason, err := d.Registry.SessionMoveRefusal(session.ID, request.Host != ""); err != nil {
		return nil, nil, err
	} else if reason != "" {
		return nil, nil, MoveRefusedError{Reason: fmt.Sprintf("session %s cannot move: %s", session.ID, reason)}
	}
	adapter, err := d.adapters().For(session)
	if err != nil {
		return nil, nil, err
	}
	_, movable := adapter.(surface.SessionMover)
	if request.Host != "" {
		if !movable {
			return nil, nil, MoveRefusedError{Reason: fmt.Sprintf("%s sessions cannot move between hosts", session.Surface)}
		}
		if _, found := d.pairedHost(request.Host); !found {
			return nil, nil, MoveRefusedError{Reason: fmt.Sprintf("no paired host %q", request.Host)}
		}
		return session, adapter, nil
	}
	rootMover, rootMovable := adapter.(surface.RootMover)
	if !movable || !rootMovable {
		return nil, nil, MoveRefusedError{Reason: fmt.Sprintf("%s sessions cannot move between accounts", session.Surface)}
	}
	if err := rootMover.CheckRoot(request.Root); err != nil {
		return nil, nil, MoveRefusedError{Reason: fmt.Sprintf("session %s did not move to %s: %s", session.ID, request.Root, err)}
	}
	return session, adapter, nil
}

func (d *Daemon) moveAfterTurn(ctx context.Context, move func(context.Context, sessionMoveRequest) (sessionMoveResult, error), request sessionMoveRequest) {
	where := request.Host
	if request.Root != "" {
		where = strings.TrimPrefix(where+" account "+request.Root, " ")
	}
	if _, err := move(ctx, request); err != nil {
		d.log.Printf("move of %s to %s, which it asked for itself, did not finish: %s", request.SessionID, where, err)
		_ = d.Registry.RecordHistory(registry.HistoryEntry{Kind: "session-operation", SessionID: request.SessionID, Result: "did not move to " + where, Error: err.Error()})
		return
	}
	d.log.Printf("moved %s to %s at the end of the turn that asked for it", request.SessionID, where)
}

// moveIn reads a move in this host holds for the requesting host.
func (d *Daemon) moveIn(r *http.Request) (registry.SessionMove, moveManifest, bool) {
	hostID, _ := requestingHost(r.Context())
	move, err := d.Registry.SessionMove(r.URL.Query().Get("id"))
	if err != nil || move.Role != "in" || move.PeerHost != hostID {
		return registry.SessionMove{}, moveManifest{}, false
	}
	var manifest moveManifest
	_ = json.Unmarshal(move.Manifest, &manifest)
	return move, manifest, true
}

func (d *Daemon) apiMoveStatusHandler(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet {
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use GET for this endpoint.")
		return
	}
	move, _, found := d.moveIn(r)
	if !found {
		writeDashboardJSON(w, http.StatusOK, moveStatus{State: moveNoRecord})
		return
	}
	if move.State == registry.MoveResumed {
		writeDashboardJSON(w, http.StatusOK, d.resumedMove(move, nil))
		return
	}
	writeDashboardJSON(w, http.StatusOK, moveStatus{State: move.State, Detail: move.Detail})
}

func (d *Daemon) resumedMove(move registry.SessionMove, session *surface.Session) moveStatus {
	dropped, err := d.Registry.MoveDroppedRelays(move.ID)
	if err != nil {
		d.log.Printf("move %s: read the relays it did not take over: %s", move.ID, err)
	}
	return moveStatus{State: registry.MoveResumed, Session: session, DroppedRelays: dropped, Listed: new(d.listsMovedIn(move.Conversation))}
}

func validMoveID(id string) bool {
	_, err := uuid.Parse(id)
	return err == nil && strings.ToLower(id) == id
}

// apiMoveCheckHandler answers whether this host would take a session, before
// its source stops or records anything. Nothing here changes.
func (d *Daemon) apiMoveCheckHandler(w http.ResponseWriter, r *http.Request) {
	manifest, ok := d.decodeMoveManifest(w, r)
	if !ok {
		return
	}
	if !validMoveID(manifest.ID) || !validMoveID(manifest.Conversation) {
		writeAPIError(w, http.StatusBadRequest, "invalid_request", "The move's id or conversation is not valid.")
		return
	}
	hostID, _ := requestingHost(r.Context())
	if _, target, err := d.checkMoveIn(r.Context(), hostID, manifest); err != nil {
		writeAPIError(w, http.StatusConflict, "move_refused", err.Error())
	} else {
		writeDashboardJSON(w, http.StatusOK, moveStatus{State: moveNoRecord, Cwd: target.cwd, Root: manifest.Root, Carries: moveCarryKinds()})
	}
}

// apiMovePrepareHandler checks this host can take a conversation and records
// the manifest the move's files are held to. Nothing here changes yet.
func (d *Daemon) apiMovePrepareHandler(w http.ResponseWriter, r *http.Request) {
	manifest, ok := d.decodeMoveManifest(w, r)
	if !ok {
		return
	}
	if !validMoveID(manifest.ID) || !validMoveID(manifest.Conversation) || manifest.Size < 0 || manifest.PartsSize < 0 || len(manifest.SHA256) != 64 {
		writeAPIError(w, http.StatusBadRequest, "invalid_request", "The move's id, conversation, size or digest is not valid.")
		return
	}
	hostID, _ := requestingHost(r.Context())
	mover, target, err := d.checkMoveIn(r.Context(), hostID, manifest)
	if err == nil {
		err = mover.CheckMoveIn(moveInOf(manifest, target.cwd))
	}
	if err != nil {
		writeAPIError(w, http.StatusConflict, "move_refused", err.Error())
		return
	}
	encoded, _ := json.Marshal(manifest)
	move, err := d.Registry.PrepareMoveIn(manifest.ID, manifest.Conversation, hostID, encoded)
	if err != nil {
		writeAPIError(w, http.StatusConflict, "move_refused", err.Error())
		return
	}
	writeDashboardJSON(w, http.StatusOK, moveStatus{State: move.State, Cwd: target.cwd, Root: manifest.Root, Carries: moveCarryKinds()})
}

func (d *Daemon) decodeMoveManifest(w http.ResponseWriter, r *http.Request) (moveManifest, bool) {
	if r.Method != http.MethodPost {
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use POST for this endpoint.")
		return moveManifest{}, false
	}
	var manifest moveManifest
	if err := decodeAPIV1JSON(w, r, &manifest, false); err != nil {
		writeAPIError(w, http.StatusBadRequest, "invalid_request", err.Error())
		return moveManifest{}, false
	}
	if hostID, _ := requestingHost(r.Context()); manifest.SourceHost != hostID {
		writeAPIError(w, http.StatusForbidden, "forbidden", "A move names its own host as its source.")
		return moveManifest{}, false
	}
	return manifest, true
}

// checkMoveIn refuses a move this host cannot take for what the source
// declares before it stops the session: the surface, who owns the
// conversation here, the checkout it lands in, and the relays, channels and
// coordinator role it carries.
func (d *Daemon) checkMoveIn(ctx context.Context, hostID string, manifest moveManifest) (surface.SessionMover, moveTarget, error) {
	mover, ok := d.adapters().ForSurface(manifest.Surface).(surface.SessionMover)
	if !ok {
		return nil, moveTarget{}, fmt.Errorf("this host cannot take %s sessions", manifest.Surface)
	}
	if owner, err := d.Registry.SessionHost(manifest.Conversation); err == nil && owner != "" && owner != hostID {
		return nil, moveTarget{}, fmt.Errorf("session %s belongs to another host here", manifest.Conversation)
	}
	target, err := d.resolveMoveTarget(ctx, manifest.ID, manifest.Checkout)
	if err != nil {
		return nil, moveTarget{}, err
	}
	if err := d.Registry.CheckMovedRelays(manifest.Conversation, d.hostIdentity().ID, manifest.Relays); err != nil {
		return nil, moveTarget{}, err
	}
	if err := d.Registry.CheckMovedChannels(d.hostIdentity().ID, manifest.Channels); err != nil {
		return nil, moveTarget{}, err
	}
	if manifest.Coordinator != nil {
		place, err := d.movedCoordinatorPlace(ctx, target.cwd)
		if err == nil {
			err = d.Registry.CheckMovedCoordinator(manifest.Conversation, manifest.Coordinator, place.projectID)
		}
		if err == nil && manifest.Alias != manifest.Coordinator.Name {
			err = fmt.Errorf("coordinator @%s moves only with its name", manifest.Coordinator.Name)
		}
		if err != nil {
			return nil, moveTarget{}, err
		}
	}
	return mover, target, nil
}

// seedMovedRelays reads the moved session's completions so far, so the
// relays it takes over forward only those that come after the move.
func (d *Daemon) seedMovedRelays(ctx context.Context, session *surface.Session, relays []registry.MovedRelay) error {
	if len(relays) == 0 {
		return nil
	}
	adapter, err := d.adapters().For(session)
	if err != nil {
		return err
	}
	reader, ok := adapter.(surface.CompletionReader)
	if !ok {
		return fmt.Errorf("%s sessions cannot be relay sources", session.Surface)
	}
	readCtx, cancel := context.WithTimeout(ctx, surfaceOperationTimeout)
	defer cancel()
	return d.Registry.SeedMovedRelaySource(readCtx, reader, session)
}

func moveInOf(manifest moveManifest, cwd string) surface.MoveIn {
	in := surface.MoveIn{MoveID: manifest.ID, Conversation: manifest.Conversation, Cwd: cwd, Title: manifest.Title, Model: manifest.Model, PermissionMode: manifest.PermissionMode, Size: manifest.Size, SHA256: manifest.SHA256, PartsSize: manifest.PartsSize, State: manifest.State, Root: manifest.Root}
	if manifest.ClaudeProject != nil {
		in.ProjectSettings = manifest.ClaudeProject.Settings
	}
	return in
}

// moveNotResumed refuses, under the conversation's hold, to set aside the
// files of a move that resumed here meanwhile.
func (d *Daemon) moveNotResumed(id string) func() error {
	return func() error {
		current, err := d.Registry.SessionMove(id)
		if err != nil {
			return err
		}
		if current.State == registry.MoveResumed {
			return registry.MoveConflictError{ID: id, State: current.State, Want: registry.MoveAborted}
		}
		return nil
	}
}

// removeMoveWorktree removes the worktree an aborted move made, unless work
// was left in it.
func (d *Daemon) removeMoveWorktree(ctx context.Context, move registry.SessionMove) {
	var manifest moveManifest
	if json.Unmarshal(move.Manifest, &manifest) != nil || validMoveCheckout(manifest.Checkout) != nil {
		return
	}
	ctx, cancel := context.WithTimeout(ctx, moveGitTimeout)
	defer cancel()
	roots, err := d.repositoryCheckouts(ctx, manifest.Checkout.Repository)
	if err != nil || len(roots) != 1 {
		return
	}
	worktree := moveWorktreePath(roots[0], move.ID)
	if _, err := os.Stat(worktree); err != nil {
		return
	}
	if _, err := projectresolve.CatalogGit(ctx, roots[0], "worktree", "remove", worktree); err != nil {
		d.log.Printf("move %s: keep worktree %s: %s", move.ID, worktree, err)
	}
}

// apiMoveTransferHandler takes a prepared conversation's files from the
// stream, resumes it and makes it a session of this host. A transfer again
// for a move already resumed answers as the first did.
func (d *Daemon) apiMoveTransferHandler(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use POST for this endpoint.")
		return
	}
	move, manifest, found := d.moveIn(r)
	if !found {
		writeAPIError(w, http.StatusNotFound, "move_unknown", "This host has no record of that move.")
		return
	}
	switch move.State {
	case registry.MoveResumed:
		session, _ := d.Registry.Session(move.Conversation)
		writeDashboardJSON(w, http.StatusOK, d.resumedMove(move, session))
		return
	case registry.MoveAborted:
		writeAPIError(w, http.StatusConflict, "move_aborted", "That move was aborted.")
		return
	}
	mover, ok := d.adapters().ForSurface(manifest.Surface).(surface.SessionMover)
	if !ok {
		writeAPIError(w, http.StatusConflict, "move_refused", fmt.Sprintf("This host cannot take %s sessions.", manifest.Surface))
		return
	}
	if err := d.Registry.SetMoveState(move.ID, registry.MoveReceived, "", registry.MovePrepared, registry.MoveReceived); err != nil {
		writeAPIError(w, http.StatusConflict, "move_refused", err.Error())
		return
	}
	ctx := context.WithoutCancel(r.Context())
	target, err := d.resolveMoveTarget(ctx, move.ID, manifest.Checkout)
	if err == nil {
		err = ensureMoveCheckout(ctx, target, manifest.Checkout)
	}
	if err != nil {
		writeAPIError(w, http.StatusConflict, "move_refused", err.Error())
		return
	}
	admit := func() error {
		current, err := d.Registry.SessionMove(move.ID)
		if err != nil {
			return err
		}
		if current.State != registry.MoveReceived {
			return fmt.Errorf("the move is %s", current.State)
		}
		return nil
	}
	in := moveInOf(manifest, target.cwd)
	undoSettings := func() error { return nil }
	if len(in.ProjectSettings) > 0 {
		carrier, ok := mover.(surface.ProjectSettingsCarrier)
		if !ok {
			writeAPIError(w, http.StatusConflict, "move_refused", fmt.Sprintf("This host cannot take the project settings of %s sessions.", manifest.Surface))
			return
		}
		if undoSettings, err = carrier.CarryProjectSettings(in); err != nil {
			writeAPIError(w, http.StatusConflict, "move_refused", fmt.Sprintf("carry the project's Claude settings: %s", err))
			return
		}
	}
	taken := false
	defer func() {
		if taken {
			return
		}
		if err := undoSettings(); err != nil {
			d.log.Printf("move %s: remove the project settings it carried: %s", move.ID, err)
		}
	}()
	session, err := mover.ReceiveMove(ctx, in, r.Body, admit)
	if err != nil {
		if errors.Is(err, surface.ErrMoveInRunning) || errors.Is(err, surface.ErrMoveInPlaced) || surface.IsDeliveryOutcomeUnknown(err) {
			writeAPIError(w, http.StatusBadGateway, "move_unknown", err.Error())
			return
		}
		if !errors.Is(err, surface.ErrMoveInRefused) {
			writeAPIError(w, http.StatusConflict, "move_refused", err.Error())
			return
		}
		// Claude here refused the conversation, so the move cannot resume
		// here and is aborted now: a repeated transfer is refused instead of
		// placing the files again.
		refusal := err
		abort := func() error {
			if current, err := d.Registry.SessionMove(move.ID); err == nil && current.State == registry.MoveAborted {
				return nil
			}
			return d.Registry.SetMoveState(move.ID, registry.MoveAborted, refusal.Error(), registry.MoveReceived)
		}
		if err := mover.DropMoveIn(ctx, manifest.Conversation, move.ID, d.moveNotResumed(move.ID), abort); err != nil {
			writeAPIError(w, http.StatusBadGateway, "move_unknown", fmt.Sprintf("%s; %s", refusal, err))
			return
		}
		d.removeMoveWorktree(ctx, move)
		writeAPIError(w, http.StatusConflict, "move_refused", refusal.Error())
		return
	}
	origin, err := d.incomingOrigin(session.ID, manifest.Origin)
	if err != nil {
		writeAPIError(w, http.StatusInternalServerError, "move_unrecorded", fmt.Sprintf("Session %s resumed here, but who started it could not be recorded: %s", session.ID, err))
		return
	}
	if err := d.seedMovedRelays(ctx, session, manifest.Relays); err != nil {
		writeAPIError(w, http.StatusBadGateway, "move_unknown", fmt.Sprintf("Session %s resumed here, but its history could not be read for the relays it takes over: %s", session.ID, err))
		return
	}
	var place movedLeadPlace
	if manifest.Coordinator != nil {
		if place, err = d.movedCoordinatorPlace(ctx, target.cwd); err != nil {
			writeAPIError(w, http.StatusInternalServerError, "move_unrecorded", fmt.Sprintf("Session %s resumed here, but the project it coordinates could not be found: %s", session.ID, err))
			return
		}
	}
	err = d.restartSessionJournal(session.ID, func() error {
		d.catalog.mu.Lock()
		defer d.catalog.mu.Unlock()
		err := d.Registry.TakeMovedSession(move.ID, *session, manifest.Alias, manifest.PinnedAt, origin, manifest.MoveCarry, d.hostIdentity().ID, place.MovedCoordinatorPlace)
		if err == nil {
			d.publishCommittedHostWriteLocked("move " + move.ID)
		}
		return err
	})
	if err != nil {
		writeAPIError(w, http.StatusInternalServerError, "move_unrecorded", fmt.Sprintf("Session %s resumed here, but its move was not recorded: %s", session.ID, err))
		return
	}
	taken = true
	_ = d.Registry.RecordHistory(registry.HistoryEntry{Kind: "session-operation", SessionID: session.ID, Result: "moved here from " + requestingHostName(r.Context())})
	d.takeMovedAccount(ctx, session, manifest.Account)
	d.invalidateDashboard()
	d.requestCatalogDiscovery()
	writeDashboardJSON(w, http.StatusOK, d.resumedMove(move, session))
}

func (d *Daemon) apiMoveAbortHandler(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use POST for this endpoint.")
		return
	}
	id, conversation := r.URL.Query().Get("id"), r.URL.Query().Get("conversation")
	if !validMoveID(id) || !validMoveID(conversation) {
		writeAPIError(w, http.StatusBadRequest, "invalid_request", "The move's id and conversation are required.")
		return
	}
	hostID, _ := requestingHost(r.Context())
	var move registry.SessionMove
	abort := func() error {
		var err error
		move, err = d.Registry.AbortMoveIn(id, conversation, hostID)
		return err
	}
	var err error
	if existing, findErr := d.Registry.SessionMove(id); findErr == nil && existing.Role == "in" && existing.PeerHost == hostID && existing.Conversation == conversation && existing.State == registry.MoveReceived {
		mover := d.moverOf(existing)
		if mover == nil {
			writeAPIError(w, http.StatusConflict, "move_refused", "This host cannot check that move.")
			return
		}
		err = mover.DropMoveIn(r.Context(), conversation, id, d.moveNotResumed(id), abort)
		if errors.Is(err, surface.ErrMoveInRunning) {
			writeAPIError(w, http.StatusConflict, "move_running", "The moved session already runs here; transfer again to finish the move.")
			return
		}
		if errors.Is(err, surface.ErrMoveInPlaced) {
			writeAPIError(w, http.StatusInternalServerError, "move_unsettled", err.Error())
			return
		}
		if err == nil {
			d.removeMoveWorktree(r.Context(), existing)
		}
	} else {
		err = abort()
	}
	var conflict registry.MoveConflictError
	switch {
	case errors.As(err, &conflict) && conflict.State == registry.MoveResumed:
		writeAPIError(w, http.StatusConflict, "move_resumed", "That move already resumed the session here.")
	case err != nil:
		writeAPIError(w, http.StatusConflict, "move_refused", err.Error())
	default:
		writeDashboardJSON(w, http.StatusOK, moveStatus{State: move.State, Detail: move.Detail})
	}
}

func (d *Daemon) outgoingOrigin(sessionID string) (*moveOrigin, error) {
	stored, found, err := d.Registry.SessionOrigin(sessionID)
	if err != nil || !found {
		return nil, err
	}
	origin := &moveOrigin{Via: stored.Via}
	if stored.CreatorID == "" {
		return origin, nil
	}
	origin.CreatorName = d.senderName(stored.CreatorID)
	if hostID, raw, ok := surface.UnrepliableSenderOf(stored.CreatorID); ok {
		origin.CreatorHost, origin.Creator = hostID, raw
		return origin, nil
	}
	owner, err := d.Registry.SessionHost(stored.CreatorID)
	if err != nil {
		return nil, fmt.Errorf("find the host of %s, which started %s: %w", stored.CreatorID, sessionID, err)
	}
	if owner == "" {
		owner = d.hostIdentity().ID
	}
	origin.CreatorHost, origin.Creator = owner, stored.CreatorID
	return origin, nil
}

// incomingOrigin names a moved session's creator as this host knows it: its
// own session, a paired host's mirrored one, or a stand-in with no reply
// address.
func (d *Daemon) incomingOrigin(sessionID string, origin *moveOrigin) (*registry.SessionOrigin, error) {
	if origin == nil {
		return nil, nil
	}
	recorded := &registry.SessionOrigin{SessionID: sessionID, Via: origin.Via}
	if origin.Creator == "" {
		return recorded, nil
	}
	owner, err := d.Registry.SessionHost(origin.Creator)
	switch {
	case err == nil && (owner == origin.CreatorHost || owner == "" && origin.CreatorHost == d.hostIdentity().ID):
		recorded.CreatorID = origin.Creator
		return recorded, nil
	case err != nil && !errors.Is(err, sql.ErrNoRows):
		return nil, err
	}
	recorded.CreatorID, err = d.Registry.EnsureUnrepliableSender(origin.CreatorHost, origin.Creator, origin.CreatorName)
	return recorded, err
}

type movedLeadPlace struct {
	registry.MovedCoordinatorPlace
	projectID string
}

func (d *Daemon) movedCoordinatorPlace(ctx context.Context, cwd string) (movedLeadPlace, error) {
	project, err := projectresolve.ResolvePathProject(ctx, d.Registry, cwd)
	if err != nil {
		return movedLeadPlace{}, err
	}
	if project == nil {
		return movedLeadPlace{MovedCoordinatorPlace: registry.MovedCoordinatorPlace{Cwd: cwd}}, nil
	}
	return movedLeadPlace{MovedCoordinatorPlace: registry.MovedCoordinatorPlace{ProjectRoot: project.RootPath, Cwd: cwd}, projectID: project.ID}, nil
}
