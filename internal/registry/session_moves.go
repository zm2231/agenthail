package registry

import (
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"sort"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
)

// A move out is waiting while its session is busy and nothing is held for
// it, preparing until its request may have left this daemon, sent from then
// until the target resumed it (done) or provably never will (failed). A move in is prepared once the target accepted the manifest,
// received while the conversation's files arrive, and resumed or aborted.
const (
	MoveWaiting   = "waiting"
	MovePreparing = "preparing"
	MoveSent      = "sent"
	MoveDone      = "done"
	MoveFailed    = "failed"
	MovePrepared  = "prepared"
	MoveReceived  = "received"
	MoveResumed   = "resumed"
	MoveAborted   = "aborted"
)

type SessionMove struct {
	ID           string          `json:"id"`
	Conversation string          `json:"conversation"`
	PeerHost     string          `json:"peerHost"`
	Role         string          `json:"role"`
	State        string          `json:"state"`
	Manifest     json.RawMessage `json:"manifest,omitempty"`
	Detail       string          `json:"detail,omitempty"`
	HandoverSeq  uint64          `json:"handoverSeq,omitempty"`
	CreatedAt    time.Time       `json:"createdAt"`
	UpdatedAt    time.Time       `json:"updatedAt"`
}

var ErrMoveNotFound = errors.New("no such move")

// MoveConflictError refuses a move whose state does not allow the step.
type MoveConflictError struct {
	ID    string
	State string
	Want  string
}

func (e MoveConflictError) Error() string {
	return fmt.Sprintf("move %s is %s, not %s", e.ID, e.State, e.Want)
}

func scanSessionMove(row rowScanner) (SessionMove, error) {
	var move SessionMove
	var manifest []byte
	var created, updated string
	if err := row.Scan(&move.ID, &move.Conversation, &move.PeerHost, &move.Role, &move.State, &manifest, &move.Detail, &move.HandoverSeq, &created, &updated); err != nil {
		return SessionMove{}, err
	}
	if len(manifest) > 0 {
		move.Manifest = manifest
	}
	move.CreatedAt, _ = parseTimestamp(created)
	move.UpdatedAt, _ = parseTimestamp(updated)
	return move, nil
}

const sessionMoveColumns = `id,conversation,peer_host,role,state,manifest,detail,handover_seq,created_at,updated_at`

func manifestHandoverSeq(manifest []byte) uint64 {
	var declared struct {
		HandoverSeq uint64 `json:"handoverSeq"`
	}
	_ = json.Unmarshal(manifest, &declared)
	return declared.HandoverSeq
}

func (r *Registry) HandoverSeq(conversation string) (uint64, error) {
	var seq uint64
	err := r.read.QueryRow(`SELECT handover_seq FROM sessions WHERE id=?`, conversation).Scan(&seq)
	if errors.Is(err, sql.ErrNoRows) {
		return 0, nil
	}
	return seq, err
}

func (r *Registry) SessionMove(id string) (SessionMove, error) {
	move, err := scanSessionMove(r.read.QueryRow(`SELECT `+sessionMoveColumns+` FROM session_moves WHERE id=?`, id))
	if errors.Is(err, sql.ErrNoRows) {
		return SessionMove{}, ErrMoveNotFound
	}
	return move, err
}

// SessionMoves lists moves, newest first; unfinished limits them to moves
// out still waiting, preparing or sent.
func (r *Registry) SessionMoves(unfinished bool) ([]SessionMove, error) {
	query := `SELECT ` + sessionMoveColumns + ` FROM session_moves`
	if unfinished {
		query += ` WHERE role='out' AND state IN ('waiting','preparing','sent')`
	}
	return queryRows(r.read, []SessionMove{}, scanSessionMove, query+` ORDER BY created_at DESC, id`)
}

// SessionMoveRefusal names what keeps a local session from moving: another
// host owning it, a move already holding it or a delivery in flight. A move
// to another host (toHost) is also refused for what it cannot carry there: the
// coordinator of a project that is not a Git repository and a relay tied to a
// channel or behind on its completions. A move between roots of this host
// keeps the session's id, alias, relays, channels and coordinator role in
// place. It is empty when nothing refuses the move.
func (r *Registry) SessionMoveRefusal(conversation string, toHost bool) (string, error) {
	var owner string
	if err := r.read.QueryRow(`SELECT host_id FROM sessions WHERE id=?`, conversation).Scan(&owner); err != nil {
		return "", err
	}
	if owner != "" {
		return "it runs on another host", nil
	}
	checks := []struct {
		query  string
		reason string
	}{
		{`SELECT EXISTS(SELECT 1 FROM session_moves WHERE conversation=? AND role='out' AND state IN ('preparing','sent'))`, "a move of it has not finished"},
		{`SELECT EXISTS(SELECT 1 FROM message_queue WHERE session_id=? AND status IN ('pending','inflight') AND status='inflight')`, "a message to it is being delivered"},
	}
	for _, check := range checks {
		var found bool
		if err := r.read.QueryRow(check.query, conversation).Scan(&found); err != nil {
			return "", err
		}
		if found {
			return check.reason, nil
		}
	}
	if !toHost {
		return "", nil
	}
	if reason, err := coordinatorMoveRefusal(r.read, conversation); err != nil || reason != "" {
		return reason, err
	}
	return relayMoveRefusal(r.read, conversation)
}

// BeginMoveOut records a move out as preparing. Only one move out of a
// conversation can be unfinished at a time. A move to another host carries
// the relays, channels and coordinator role it declared: any change to them
// since refuses the move, as does a completion its relays have not forwarded.
// A move between roots of this host (peerHost is self) carries nothing; they
// stay as they are. A move that waited for its session takes over its own
// waiting record; any other waiting move of the session refuses this one.
func (r *Registry) BeginMoveOut(id, conversation, peerHost string, manifest []byte, carry MoveCarry, self string) error {
	tx, err := r.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	var busy bool
	if err := tx.QueryRow(`SELECT EXISTS(SELECT 1 FROM session_moves WHERE conversation=? AND role='out' AND state IN ('preparing','sent'))`, conversation).Scan(&busy); err != nil {
		return err
	}
	if busy {
		return fmt.Errorf("a move of %s has not finished", conversation)
	}
	if peerHost != self {
		if err := movedCarryHoldsTx(tx, conversation, carry, self); err != nil {
			return err
		}
	}
	var waiting string
	err = tx.QueryRow(`SELECT id FROM session_moves WHERE conversation=? AND role='out' AND state=?`, conversation, MoveWaiting).Scan(&waiting)
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return err
	}
	if waiting != id {
		var state string
		switch err := tx.QueryRow(`SELECT state FROM session_moves WHERE id=?`, id).Scan(&state); {
		case err == nil:
			return MoveConflictError{ID: id, State: state, Want: MoveWaiting}
		case !errors.Is(err, sql.ErrNoRows):
			return err
		}
	}
	stamp := formatTimestamp(r.now())
	switch {
	case waiting == id:
		if _, err := tx.Exec(`UPDATE session_moves SET peer_host=?,state=?,manifest=?,handover_seq=?,detail='',updated_at=? WHERE id=?`, peerHost, MovePreparing, manifest, manifestHandoverSeq(manifest), stamp, id); err != nil {
			return err
		}
	case waiting != "":
		return fmt.Errorf("move %s of %s is waiting for it to be idle; cancel it first", waiting, conversation)
	default:
		if _, err := tx.Exec(`INSERT INTO session_moves(id,conversation,peer_host,role,state,manifest,handover_seq,created_at,updated_at) VALUES(?,?,?,'out',?,?,?,?,?)`, id, conversation, peerHost, MovePreparing, manifest, manifestHandoverSeq(manifest), stamp, stamp); err != nil {
			return err
		}
	}
	return tx.Commit()
}

type WaitingMoveError struct {
	Move SessionMove
}

func (e WaitingMoveError) Error() string {
	if e.Move.State == MoveWaiting {
		return fmt.Sprintf("move %s of %s is already waiting for it to be idle; agenthail move cancel %s drops it", e.Move.ID, e.Move.Conversation, e.Move.ID)
	}
	return fmt.Sprintf("a move of %s has not finished", e.Move.Conversation)
}

// QueueMoveOut holds nothing for the session while it is busy: request is
// what the move runs with once it is idle. A session has at most one
// unfinished move out.
func (r *Registry) QueueMoveOut(id, conversation, peerHost string, request []byte, detail string) error {
	tx, err := r.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	existing, err := scanSessionMove(tx.QueryRow(`SELECT `+sessionMoveColumns+` FROM session_moves WHERE conversation=? AND role='out' AND state IN ('waiting','preparing','sent') ORDER BY created_at LIMIT 1`, conversation))
	switch {
	case err == nil:
		return WaitingMoveError{Move: existing}
	case !errors.Is(err, sql.ErrNoRows):
		return err
	}
	stamp := formatTimestamp(r.now())
	if _, err := tx.Exec(`INSERT INTO session_moves(id,conversation,peer_host,role,state,manifest,detail,created_at,updated_at) VALUES(?,?,?,'out',?,?,?,?,?)`, id, conversation, peerHost, MoveWaiting, request, detail, stamp, stamp); err != nil {
		return err
	}
	return tx.Commit()
}

func (r *Registry) WaitingMove(conversation string) (SessionMove, bool, error) {
	move, err := scanSessionMove(r.read.QueryRow(`SELECT `+sessionMoveColumns+` FROM session_moves WHERE conversation=? AND role='out' AND state=?`, conversation, MoveWaiting))
	if errors.Is(err, sql.ErrNoRows) {
		return SessionMove{}, false, nil
	}
	return move, err == nil, err
}

func movedCarryHoldsTx(tx *sql.Tx, conversation string, carry MoveCarry, self string) error {
	current, err := moveCarry(tx, conversation, self)
	if err != nil {
		return err
	}
	if !current.equal(carry) {
		return fmt.Errorf("the relays, channels or coordinator role of %s changed while the move was prepared; move it again", conversation)
	}
	if reason, err := relayMoveRefusal(tx, conversation); err != nil {
		return err
	} else if reason != "" {
		return errors.New(reason)
	}
	return nil
}

// SetMoveState moves a move from one of from to state, recording detail.
func (r *Registry) SetMoveState(id, state, detail string, from ...string) error {
	tx, err := r.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if _, err := setMoveStateTx(tx, r.now(), id, state, detail, from...); err != nil {
		return err
	}
	return r.commitMoveIn(tx)
}

// EndMove settles a move as state and records its outcome in the session's
// history in the same commit, so a reader that sees how the move ended also
// sees the entry. A move already in state records nothing again.
func (r *Registry) EndMove(id, state, detail string, outcome HistoryEntry, from ...string) error {
	tx, err := r.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if err := endMoveTx(tx, r.now(), id, state, detail, outcome, from...); err != nil {
		return err
	}
	return r.commitMoveIn(tx)
}

func endMoveTx(tx *sql.Tx, now time.Time, id, state, detail string, outcome HistoryEntry, from ...string) error {
	changed, err := setMoveStateTx(tx, now, id, state, detail, from...)
	if err != nil || !changed {
		return err
	}
	return recordHistory(tx, outcome)
}

// hostNameTx names a paired host, or gives its id when it is not paired.
func hostNameTx(tx *sql.Tx, hostID string) (string, error) {
	name := hostID
	if err := tx.QueryRow(`SELECT name FROM hosts WHERE host_id=?`, hostID).Scan(&name); err != nil && !errors.Is(err, sql.ErrNoRows) {
		return "", err
	}
	return name, nil
}

func setMoveStateTx(tx *sql.Tx, now time.Time, id, state, detail string, from ...string) (bool, error) {
	var current string
	err := tx.QueryRow(`SELECT state FROM session_moves WHERE id=?`, id).Scan(&current)
	if errors.Is(err, sql.ErrNoRows) {
		return false, ErrMoveNotFound
	}
	if err != nil {
		return false, err
	}
	if current == state {
		return false, nil
	}
	allowed := len(from) == 0
	for _, candidate := range from {
		allowed = allowed || candidate == current
	}
	if !allowed {
		return false, MoveConflictError{ID: id, State: current, Want: fmt.Sprint(from)}
	}
	_, err = tx.Exec(`UPDATE session_moves SET state=?,detail=?,updated_at=?,outcome_unknown_at='' WHERE id=?`, state, detail, formatTimestamp(now), id)
	return err == nil, err
}

// PrepareMoveIn records a move in as prepared with the manifest the source
// declared. Preparing it again with the same manifest is a no-op; a move
// already aborted, or prepared with another manifest, is refused.
func (r *Registry) PrepareMoveIn(id, conversation, sourceHost string, manifest []byte) (SessionMove, error) {
	tx, err := r.db.Begin()
	if err != nil {
		return SessionMove{}, err
	}
	defer tx.Rollback()
	existing, err := scanSessionMove(tx.QueryRow(`SELECT `+sessionMoveColumns+` FROM session_moves WHERE id=?`, id))
	if err == nil {
		if existing.Role != "in" || existing.PeerHost != sourceHost || existing.Conversation != conversation || string(existing.Manifest) != string(manifest) {
			return SessionMove{}, fmt.Errorf("move %s was already prepared differently", id)
		}
		if existing.State == MoveAborted {
			return SessionMove{}, MoveConflictError{ID: id, State: existing.State, Want: MovePrepared}
		}
		return existing, tx.Commit()
	}
	if !errors.Is(err, sql.ErrNoRows) {
		return SessionMove{}, err
	}
	stamp := formatTimestamp(r.now())
	if _, err := tx.Exec(`UPDATE session_moves SET state=?,detail='superseded by a later move from the same host',updated_at=? WHERE conversation=? AND role='in' AND peer_host=? AND state=? AND id<>?`, MoveAborted, stamp, conversation, sourceHost, MovePrepared, id); err != nil {
		return SessionMove{}, err
	}
	var open bool
	if err := tx.QueryRow(`SELECT EXISTS(SELECT 1 FROM session_moves WHERE conversation=? AND id<>? AND ((role='out' AND state IN ('preparing','sent')) OR (role='in' AND state IN ('prepared','received'))))`, conversation, id).Scan(&open); err != nil {
		return SessionMove{}, err
	}
	if open {
		return SessionMove{}, fmt.Errorf("another move of %s has not finished here", conversation)
	}
	if _, err := tx.Exec(`INSERT INTO session_moves(id,conversation,peer_host,role,state,manifest,handover_seq,created_at,updated_at) VALUES(?,?,?,'in',?,?,?,?,?)`, id, conversation, sourceHost, MovePrepared, manifest, manifestHandoverSeq(manifest), stamp, stamp); err != nil {
		return SessionMove{}, err
	}
	move, err := scanSessionMove(tx.QueryRow(`SELECT `+sessionMoveColumns+` FROM session_moves WHERE id=?`, id))
	if err != nil {
		return SessionMove{}, err
	}
	return move, r.commitMoveIn(tx)
}

// AbortMoveIn records that a move in will never be taken. A move not seen
// yet is recorded as aborted too, so a request that arrives late is refused.
// A move already resumed cannot be aborted.
func (r *Registry) AbortMoveIn(id, conversation, sourceHost string) (SessionMove, error) {
	tx, err := r.db.Begin()
	if err != nil {
		return SessionMove{}, err
	}
	defer tx.Rollback()
	stamp := formatTimestamp(r.now())
	existing, err := scanSessionMove(tx.QueryRow(`SELECT `+sessionMoveColumns+` FROM session_moves WHERE id=?`, id))
	switch {
	case errors.Is(err, sql.ErrNoRows):
		if _, err := tx.Exec(`INSERT INTO session_moves(id,conversation,peer_host,role,state,created_at,updated_at) VALUES(?,?,?,'in',?,?,?)`, id, conversation, sourceHost, MoveAborted, stamp, stamp); err != nil {
			return SessionMove{}, err
		}
	case err != nil:
		return SessionMove{}, err
	case existing.Role != "in" || existing.PeerHost != sourceHost:
		return SessionMove{}, fmt.Errorf("move %s is not a move from this host", id)
	case existing.State == MoveResumed:
		return existing, MoveConflictError{ID: id, State: existing.State, Want: MoveAborted}
	case existing.State == MoveAborted:
		return existing, nil
	default:
		if _, err := setMoveStateTx(tx, r.now(), id, MoveAborted, "aborted by the source", MovePrepared, MoveReceived); err != nil {
			return SessionMove{}, err
		}
	}
	move, err := scanSessionMove(tx.QueryRow(`SELECT `+sessionMoveColumns+` FROM session_moves WHERE id=?`, id))
	if err != nil {
		return SessionMove{}, err
	}
	return move, r.commitMoveIn(tx)
}

// TakeMovedSession makes an arrived conversation a local session of this
// host and records its move as resumed, in one transaction. The row the
// source host mirrored here is taken over; a row another host owns is taken
// only once that host no longer serves it.
// The source's alias is bound here when it is free.
func (r *Registry) TakeMovedSession(moveID string, session surface.Session, alias string, pinnedAt time.Time, origin *SessionOrigin, carry MoveCarry, self string, place MovedCoordinatorPlace) error {
	tx, err := r.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	move, err := scanSessionMove(tx.QueryRow(`SELECT `+sessionMoveColumns+` FROM session_moves WHERE id=?`, moveID))
	if errors.Is(err, sql.ErrNoRows) {
		return ErrMoveNotFound
	}
	if err != nil {
		return err
	}
	if move.Role != "in" || move.Conversation != session.ID {
		return fmt.Errorf("move %s does not bring %s here", moveID, session.ID)
	}
	if move.State != MoveReceived && move.State != MoveResumed {
		return MoveConflictError{ID: moveID, State: move.State, Want: MoveReceived}
	}
	var owner string
	err = tx.QueryRow(`SELECT host_id FROM sessions WHERE id=?`, session.ID).Scan(&owner)
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return err
	}
	// The source's mirrored row stays listed until this host's first row of
	// the session replaces it (RecordCatalogSession), so no read finds the
	// session in neither.
	if err == nil && owner == move.PeerHost {
		if _, err := tx.Exec(`UPDATE sessions SET host_id='',updated_at=datetime('now') WHERE id=?`, session.ID); err != nil {
			return err
		}
	}
	if _, err := registerSessionTx(tx, session); err != nil {
		return err
	}
	if _, err := tx.Exec(`UPDATE sessions SET pinned_at_ms=?,handover_seq=MAX(handover_seq,?) WHERE id=?`, milliOrZero(pinnedAt), move.HandoverSeq, session.ID); err != nil {
		return err
	}
	if alias != "" {
		var holder string
		err := tx.QueryRow(`SELECT session_id FROM aliases WHERE name=?`, alias).Scan(&holder)
		switch {
		case errors.Is(err, sql.ErrNoRows):
			if err := setAliasTx(tx, alias, session.ID, r.now()); err != nil {
				return err
			}
		case err != nil:
			return err
		}
	}
	if origin != nil {
		if err := origin.valid(); err != nil {
			return err
		}
		if _, err := tx.Exec(`INSERT INTO session_origins(session_id,via,creator_session_id) VALUES(?,?,?) ON CONFLICT(session_id) DO UPDATE SET via=excluded.via,creator_session_id=excluded.creator_session_id`, session.ID, string(origin.Via), origin.CreatorID); err != nil {
			return err
		}
	}
	if move.State == MoveReceived {
		if err := insertMovedRelaysTx(tx, moveID, session.ID, carry.Relays, r.now()); err != nil {
			return err
		}
		if err := insertMovedChannelsTx(tx, session.ID, self, carry.Channels); err != nil {
			return err
		}
		if err := insertMovedCoordinatorTx(tx, session.ID, alias, move.PeerHost, carry.Coordinator, place, r.now()); err != nil {
			return err
		}
		if err := recordSendersUnknownTx(tx, session.ID, max(carry.SendersUnknownBefore, r.now().UnixMilli())); err != nil {
			return err
		}
		if err := forgetMovedJournalTx(tx, session.ID); err != nil {
			return err
		}
	}
	source, err := hostNameTx(tx, move.PeerHost)
	if err != nil {
		return err
	}
	arrived := HistoryEntry{Kind: "session-operation", SessionID: session.ID, Result: "moved here from " + source}
	if err := endMoveTx(tx, r.now(), moveID, MoveResumed, "", arrived, MoveReceived); err != nil {
		return err
	}
	return r.commitMoveIn(tx)
}

// countUnheld counts the queued items a move fails rather than hands over.
func countUnheld(items []MovedQueueItem, held map[int64]HeldSend) int {
	count := 0
	for _, item := range items {
		if _, ok := held[item.ID]; !ok {
			count++
		}
	}
	return count
}

// HeldSend is a queued message a move hands to the target host, with the
// exact request the target will apply.
type HeldSend struct {
	QueueID int64
	Key     string
	Request []byte
}

// MovedQueueItem is a message queued for a conversation that is moving.
type MovedQueueItem struct {
	ID              int64
	Message         string
	Key             string
	SourceSessionID string
	BusyDelivery    string
	RelayHops       int
	Operation       QueueOperation
	Uploads         string
	QueuedAt        time.Time
}

func (r *Registry) pendingMoveQueue(tx rowQuerier, conversation string) ([]MovedQueueItem, error) {
	return queryRows(tx, []MovedQueueItem{}, func(row rowScanner) (MovedQueueItem, error) {
		var item MovedQueueItem
		var queuedAt string
		err := row.Scan(&item.ID, &item.Message, &item.Key, &item.SourceSessionID, &item.BusyDelivery, &item.RelayHops, &item.Operation, &item.Uploads, &queuedAt)
		if err == nil {
			item.QueuedAt, err = parseSQLiteTimestamp(queuedAt)
		}
		return item, err
	}, `SELECT id,message,delivery_key,source_session_id,busy_delivery,relay_hops,operation,uploads,queued_at FROM message_queue WHERE session_id=? AND host_request='' AND status IN ('pending','inflight') AND status='pending' ORDER BY id`, conversation)
}

// CompleteMoveOut hands a conversation the target resumed to the target, in
// one transaction: the target owns it from here, so every read and send of
// it routes there; its local alias is released; each queued message becomes
// a send held for the target; and the move is done. A queued operation the
// target cannot take as a send fails instead. The row is mirrored at once
// with placeholder, the projection shown until the target reports the
// session itself, so the target serves it from the moment it owns it.
func (r *Registry) CompleteMoveOut(moveID string, placeholder MovePlaceholder) ([]CatalogEvent, error) {
	for attempt := 0; attempt < 5; attempt++ {
		move, err := r.SessionMove(moveID)
		if err != nil {
			return nil, err
		}
		if move.State == MoveDone {
			return nil, nil
		}
		items, err := r.pendingMoveQueue(r.read, move.Conversation)
		if err != nil {
			return nil, err
		}
		held := map[int64]HeldSend{}
		for _, item := range items {
			if item.Operation != QueueOperationMessage || item.Uploads != "" && item.Uploads != "[]" {
				continue
			}
			key := item.Key
			if key == "" {
				key = fmt.Sprintf("move-%s-%d", moveID, item.ID)
			}
			request, err := r.hostSendRequest(HostSend{SessionID: move.Conversation, Message: item.Message, Key: key, SourceSessionID: item.SourceSessionID, BusyDelivery: item.BusyDelivery, RelayHops: item.RelayHops, SentAt: item.QueuedAt})
			if err != nil {
				return nil, err
			}
			held[item.ID] = HeldSend{QueueID: item.ID, Key: key, Request: request}
		}
		events, retry, err := r.completeMoveOutTx(move, items, held, placeholder)
		if err == nil && !retry && len(held) > 0 {
			r.signalChange(ChangeHostDeliveries)
		}
		if err != nil || !retry {
			return events, err
		}
	}
	return nil, fmt.Errorf("move %s: the queue kept changing while it was handed over", moveID)
}

// MovePlaceholder is the mirrored row a moved session shows until its new
// host reports it.
type MovePlaceholder struct {
	EntityID          string
	Projection        json.RawMessage
	UnavailableReason string
}

func (r *Registry) completeMoveOutTx(move SessionMove, items []MovedQueueItem, held map[int64]HeldSend, placeholder MovePlaceholder) ([]CatalogEvent, bool, error) {
	tx, err := r.db.Begin()
	if err != nil {
		return nil, false, err
	}
	defer tx.Rollback()
	current, err := r.pendingMoveQueue(tx, move.Conversation)
	if err != nil {
		return nil, false, err
	}
	if len(current) != len(items) {
		return nil, true, nil
	}
	for index := range current {
		if current[index].ID != items[index].ID {
			return nil, true, nil
		}
	}
	target, err := hostNameTx(tx, move.PeerHost)
	if err != nil {
		return nil, false, err
	}
	outcome := HistoryEntry{Kind: "session-operation", SessionID: move.Conversation, Result: "moved to " + target}
	if err := endMoveTx(tx, r.now(), move.ID, MoveDone, "", outcome, MoveSent); err != nil {
		return nil, false, err
	}
	if err := cancelTaskTx(tx, move.Conversation, "", r.now()); err != nil {
		return nil, false, err
	}
	var events []CatalogEvent
	var observedAt string
	if err := tx.QueryRow(`SELECT observed_at FROM catalog_sessions WHERE session_id=?`, move.Conversation).Scan(&observedAt); err == nil {
		payload, _ := json.Marshal(map[string]any{"sessionId": move.Conversation, "reason": "moved_to_host", "movedToHost": move.PeerHost, "handoverSeq": move.HandoverSeq, "rekeyedTo": placeholder.EntityID})
		event, created, err := appendCatalogEventTx(tx, CatalogEvent{DedupeKey: "session.removed:" + move.Conversation + ":move:" + move.ID, Type: "session.removed", EntityID: move.Conversation, Payload: payload})
		if err != nil {
			return nil, false, err
		}
		if created {
			events = append(events, event)
		}
		if _, err := tx.Exec(`DELETE FROM catalog_sessions WHERE session_id=?`, move.Conversation); err != nil {
			return nil, false, err
		}
	} else if !errors.Is(err, sql.ErrNoRows) {
		return nil, false, err
	}
	if err := dropMovedChannelsTx(tx, move.Conversation); err != nil {
		return nil, false, err
	}
	if err := dropMovedCoordinatorTx(tx, move.Conversation, move.PeerHost, r.now()); err != nil {
		return nil, false, err
	}
	if err := dropMovedRelaysTx(tx, move.Conversation); err != nil {
		return nil, false, err
	}
	if _, err := tx.Exec(`UPDATE sessions SET host_id=?,pid=0,pid_identity='',transcript='',has_local=0,bridge='',pinned_at_ms=0,handover_seq=MAX(handover_seq,?),updated_at=datetime('now') WHERE id=? AND host_id=''`, move.PeerHost, move.HandoverSeq, move.Conversation); err != nil {
		return nil, false, err
	}
	if _, err := tx.Exec(`UPDATE session_credentials SET revoked_at_ms=?,revoked_reason=? WHERE session_id=? AND revoked_at_ms=0`, r.now().UnixMilli(), RevokedSessionMoved, move.Conversation); err != nil {
		return nil, false, err
	}
	if err := signHandoverTx(tx, move, r.now()); err != nil {
		return nil, false, err
	}
	if _, err := tx.Exec(`DELETE FROM aliases WHERE session_id=?`, move.Conversation); err != nil {
		return nil, false, err
	}
	var projection map[string]any
	if err := json.Unmarshal(placeholder.Projection, &projection); err != nil || placeholder.EntityID == "" {
		return nil, false, fmt.Errorf("move %s: the moved row needs an entity and a projection", move.ID)
	}
	queued, err := queueCountTx(tx, move.Conversation)
	if err != nil {
		return nil, false, err
	}
	projection["queueCount"] = queued - countUnheld(items, held)
	encoded, err := json.Marshal(projection)
	if err != nil {
		return nil, false, err
	}
	movedAt := r.now().UTC()
	generation, err := nextProjectionGenerationTx(tx)
	if err != nil {
		return nil, false, err
	}
	if _, err := tx.Exec(`INSERT INTO catalog_sessions(session_id,host_project,checkout,unavailable_reason,observed_at,projection_fingerprint,projection_generation,discovery_failures,host_queue_count,waiting_on,background_tasks)
		VALUES(?,?,?,?,?,?,?,0,0,?,?)`, move.Conversation, []byte(`null`), []byte(`{}`), placeholder.UnavailableReason, formatTimestamp(movedAt), string(encoded), generation, []byte{}, []byte{}); err != nil {
		return nil, false, err
	}
	event, created, err := appendHostUpsertTx(tx, placeholder.EntityID, projection, nil, generation, movedAt, placeholder.UnavailableReason)
	if err != nil {
		return nil, false, err
	}
	if created {
		events = append(events, event)
	}
	ids := make([]int64, 0, len(items))
	for _, item := range items {
		ids = append(ids, item.ID)
	}
	sort.Slice(ids, func(i, j int) bool { return ids[i] < ids[j] })
	now := r.now()
	for _, id := range ids {
		if send, ok := held[id]; ok {
			if _, err := tx.Exec(`UPDATE message_queue SET host_request=?,delivery_key=?,evidence=?,updated_at=datetime('now') WHERE id=?`, send.Request, send.Key, surface.EvidenceQueued, id); err != nil {
				return nil, false, err
			}
			continue
		}
		failure := "the session moved to another host before this was delivered; send it again there"
		if _, err := tx.Exec(`UPDATE message_queue SET status='dead',refused=0,dead_at_ms=?,last_error=?,available_at_ms=0,inflight_at_ms=0,updated_at=datetime('now') WHERE id=?`, now.UnixMilli(), failure, id); err != nil {
			return nil, false, err
		}
		if err := finishQueuedDeliveryIntent(tx, id, failure); err != nil {
			return nil, false, err
		}
	}
	if err := syncDeliveryAsksTx(tx, now); err != nil {
		return nil, false, err
	}
	return events, false, tx.Commit()
}

// MovedTo is the host this host last moved conversation to, "" when it never
// moved it away.
func (r *Registry) MovedTo(conversation string) (string, error) {
	var host string
	err := r.read.QueryRow(`SELECT peer_host FROM session_moves WHERE conversation=? AND role='out' AND state=? ORDER BY updated_at DESC, rowid DESC LIMIT 1`, conversation, MoveDone).Scan(&host)
	if errors.Is(err, sql.ErrNoRows) {
		return "", nil
	}
	return host, err
}

func (r *Registry) commitMoveIn(tx *sql.Tx) error {
	if err := tx.Commit(); err != nil {
		return err
	}
	r.signalChange(ChangeMoveIns)
	return nil
}

// forgetMovedJournalTx drops what an earlier stay here journaled of a session
// that moves back in: the transcript it arrives with replaced the one that
// journal read, so the session is read afresh from it. Sequence numbers keep
// rising, and a reader past the dropped rows is told of the gap.
func forgetMovedJournalTx(tx *sql.Tx, sessionID string) error {
	for _, statement := range []string{
		`DELETE FROM session_journal WHERE session_id=?`,
		`DELETE FROM session_journal_body_tail WHERE session_id=?`,
		`DELETE FROM session_journal_bodies WHERE session_id=?`,
		`UPDATE session_journal_state SET retained_rows=0,retained_bytes=0,pruned_seq=MAX(pruned_seq,next_seq),pruned_before=0,seed_status='unknown',seed_seq=0,seed_identity='',history_before=-1,derived_version=0,transcript_checkpoint='' WHERE session_id=?`,
	} {
		if _, err := tx.Exec(statement, sessionID); err != nil {
			return err
		}
	}
	return nil
}
