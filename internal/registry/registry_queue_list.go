package registry

import (
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/deliverypolicy"
	"github.com/zm2231/agenthail/internal/surface"
	_ "modernc.org/sqlite"
)

type QueueRow struct {
	surface.TurnOptions
	ID              int64                    `json:"id"`
	SessionID       string                   `json:"sessionId"`
	Message         string                   `json:"message"`
	Model           string                   `json:"model,omitempty"`
	SourceSessionID string                   `json:"sourceSessionId,omitempty"`
	Status          string                   `json:"status"`
	Attempts        int                      `json:"attempts"`
	LastError       string                   `json:"lastError,omitempty"`
	Deferrals       int                      `json:"deferrals,omitempty"`
	DeferredSinceMS int64                    `json:"deferredSinceMs,omitempty"`
	QueuedAt        string                   `json:"queuedAt"`
	DeadAt          int64                    `json:"-"`
	HeldBy          QueueHold                `json:"heldBy,omitempty"`
	Historical      bool                     `json:"historical"`
	Evidence        surface.DeliveryEvidence `json:"evidence"`
	Operation       QueueOperation           `json:"operation"`
	BusyDelivery    string                   `json:"busyDelivery,omitempty"`
	Uploads         surface.Uploads          `json:"-"`
	Author          surface.Author           `json:"-"`
	AskID           string                   `json:"askId,omitempty"`
}

const QueueRetryBackoff = 5 * time.Second

const uncertainDeliveryError = "delivery outcome is unknown after daemon interruption; retry explicitly if the target did not receive it"

type QueueHold string

const (
	QueueHeldWaiting         QueueHold = "waiting"
	QueueHeldBusy            QueueHold = "busy"
	QueueHeldOffline         QueueHold = "offline"
	QueueHeldUnknown         QueueHold = "unknown"
	QueueHeldRefused         QueueHold = "refused"
	QueueHeldRetrying        QueueHold = "retrying"
	QueueHeldBehind          QueueHold = "behind"
	QueueHeldUnloaded        QueueHold = "notLoaded"
	QueueHeldLimited         QueueHold = "limited"
	QueueHeldHostUnreachable QueueHold = "hostUnreachable"
)

const queueTargetStatus = `CASE WHEN s.id IS NOT NULL AND (s.status='offline' OR NOT EXISTS (SELECT 1 FROM catalog_sessions cs WHERE cs.session_id=s.id)) THEN CASE WHEN s.surface='claude' AND s.pid>0 THEN 'idle' ELSE 'offline' END ELSE COALESCE(CASE WHEN sr.turn_observed=1 THEN sr.last_status END,s.status,'unknown') END`

const queueToPeerSocket = `%[1]s.author!='person' AND EXISTS (SELECT 1 FROM sessions ps WHERE ps.id=%[1]s.session_id AND ps.surface='claude' AND ps.transport='uds')`

func queueSteerEligible(alias string, mode deliverypolicy.Mode) string {
	choice := `%[1]s.busy_delivery='steer'`
	if mode == deliverypolicy.Steer {
		choice = `(%[1]s.busy_delivery='steer' OR %[1]s.busy_delivery='' AND NOT (` + queueToPeerSocket + `))`
	}
	return fmt.Sprintf(choice+` AND %[1]s.operation='message' AND %[1]s.model='' AND (%[1]s.turn_options='' OR %[1]s.turn_options='{}')`, alias)
}

// A row that follows the busy policy steers only once nothing earlier from its
// sender waits for a turn of its own. An explicit steer may pass them.
func queueSteerRow(alias string, mode deliverypolicy.Mode) string {
	return queueSteerOrder(alias, mode) + fmt.Sprintf(` AND NOT (%[1]s.source_session_id!='' AND EXISTS(SELECT 1 FROM message_queue sl WHERE sl.session_id=%[1]s.session_id AND sl.host_request='' AND sl.id<%[1]s.id AND sl.status IN ('pending','inflight') AND sl.source_session_id=%[1]s.source_session_id AND `, alias) + queueSteerEligible("sl", mode) + `))`
}

func queueSteerOrder(alias string, mode deliverypolicy.Mode) string {
	return queueSteerEligible(alias, mode) + fmt.Sprintf(` AND (%[1]s.busy_delivery='steer' OR %[1]s.source_session_id='' OR NOT EXISTS (SELECT 1 FROM message_queue ahead WHERE ahead.session_id=%[1]s.session_id AND ahead.source_session_id=%[1]s.source_session_id AND ahead.id<%[1]s.id AND ahead.status IN ('pending','inflight') AND NOT (`, alias) + queueSteerEligible("ahead", mode) + `)))`
}

// A row is behind while an earlier row of its sender waits, or while an
// earlier row that is due goes first.
var queueBehind = `(` + fmt.Sprintf(queueBehindSender, "q") + ` OR EXISTS(SELECT 1 FROM message_queue ah WHERE ah.session_id=q.session_id AND ah.host_request='' AND ah.id<q.id AND (ah.status='inflight' OR ` + fmt.Sprintf(queueDueRow, "ah", "?1") + `)))`

func queueHoldCase(canSteer bool, mode deliverypolicy.Mode) string {
	steer := ""
	if canSteer {
		steer = `
		WHEN ` + queueTargetStatus + `='busy' AND ` + queueSteerOrder("q", mode) + ` THEN CASE WHEN EXISTS(SELECT 1 FROM message_queue m WHERE m.session_id=q.session_id AND m.host_request='' AND m.id<q.id AND (m.status='inflight' OR m.status='pending' AND (m.available_at_ms<=?1 OR q.source_session_id!='' AND m.source_session_id=q.source_session_id)) AND ` + queueSteerOrder("m", mode) + `) THEN 'behind' WHEN q.refused=1 AND q.available_at_ms>?1 THEN 'refused' WHEN q.available_at_ms>?1 THEN 'retrying' ELSE '' END`
	}
	return `CASE WHEN q.status!='pending' THEN ''
		WHEN q.host_request!='' THEN 'hostUnreachable'
		WHEN ` + fmt.Sprintf(limitHeldFilter, "q.session_id") + ` THEN 'limited'
		WHEN ` + fmt.Sprintf(queueToPeerSocket, "q") + ` AND ` + fmt.Sprintf(queuePeerRow, "q") + ` THEN CASE WHEN ` + queueBehind + ` THEN 'behind' WHEN q.refused=1 AND q.available_at_ms>?1 THEN 'refused' WHEN q.available_at_ms>?1 THEN 'retrying' ELSE '' END
		WHEN EXISTS(SELECT 1 FROM asks a WHERE a.session_id=q.session_id AND a.origin='permission' AND a.state='open') THEN 'waiting'` + steer + `
		WHEN ` + queueTargetStatus + `='busy' THEN 'busy'
		WHEN ` + queueTargetStatus + `='offline' THEN 'offline'
		WHEN ` + queueTargetStatus + ` NOT IN ('idle','notLoaded') THEN 'unknown'
		WHEN ` + queueTargetStatus + `='notLoaded' AND NOT (COALESCE(s.surface,'')='codex' AND COALESCE(s.transport,'')='desktop') THEN 'notLoaded'
		WHEN ` + queueBehind + ` THEN 'behind'
		WHEN q.refused=1 AND q.available_at_ms>?1 THEN 'refused'
		WHEN q.available_at_ms>?1 THEN 'retrying'
		ELSE '' END`
}

func queueRowSelect(mode deliverypolicy.Mode) string {
	return `SELECT q.id,q.session_id,q.message,q.model,q.source_session_id,q.turn_options,q.status,q.attempts,q.last_error,q.deferrals,q.deferred_since_ms,q.queued_at,q.dead_at_ms,q.evidence,q.operation,q.busy_delivery,q.uploads,q.author,
	` + queueHoldCase(true, mode) + `,
	` + queueHoldCase(false, mode) + `,
	COALESCE(s.surface,''),COALESCE(s.transport,''),COALESCE(s.bridge,''),COALESCE(s.runtime_kind,'')
	FROM message_queue q LEFT JOIN sessions s ON s.id=q.session_id LEFT JOIN session_runtime sr ON sr.session_id=q.session_id`
}

func scanQueueRow(scanner rowScanner, adapters surface.Adapters, now time.Time) (QueueRow, error) {
	var row QueueRow
	var evidence, targetSurface, transport, bridge, runtimeKind string
	var steerHold, otherHold QueueHold
	if err := scanner.Scan(&row.ID, &row.SessionID, &row.Message, &row.Model, &row.SourceSessionID, &row.TurnOptions, &row.Status, &row.Attempts, &row.LastError, &row.Deferrals, &row.DeferredSinceMS, &row.QueuedAt, &row.DeadAt, &evidence, &row.Operation, &row.BusyDelivery, &row.Uploads, &row.Author, &steerHold, &otherHold, &targetSurface, &transport, &bridge, &runtimeKind); err != nil {
		return QueueRow{}, err
	}
	target := &surface.Session{ID: row.SessionID, Surface: surface.SurfaceKind(targetSurface), Transport: transport, Bridge: bridge, RuntimeKind: surface.RuntimeKind(runtimeKind)}
	row.HeldBy = otherHold
	if adapter, err := adapters.For(target); err == nil && surface.CanSteer(adapter, target) {
		row.HeldBy = steerHold
	}
	row.Historical = queueRowIsHistorical(row, now)
	row.Evidence = queueEvidence(row, surface.DeliveryEvidence(evidence))
	return row, nil
}

func (r *Registry) ListQueue(includeDelivered bool, adapters surface.Adapters) ([]QueueRow, error) {
	now := r.now()
	query := queueRowSelect(r.busyMode())
	args := []any{now.UnixMilli()}
	if !includeDelivered {
		query += ` WHERE q.status NOT IN ('delivered','canceled') AND (q.status!='dead' OR q.dead_at_ms>?)`
		args = append(args, now.Add(-deadReviewWindow).UnixMilli())
	}
	query += ` ORDER BY q.id`
	rows, err := r.read.Query(query, args...)
	if err != nil {
		return nil, err
	}
	listed, err := appendRows(make([]QueueRow, 0), rows, func(row rowScanner) (QueueRow, error) {
		return scanQueueRow(row, adapters, now)
	})
	if err != nil {
		return nil, err
	}
	return r.linkQueueAsks(listed)
}

func (r *Registry) QueueItem(id int64, adapters surface.Adapters) (*QueueRow, error) {
	now := r.now()
	row, err := scanQueueRow(r.read.QueryRow(queueRowSelect(r.busyMode())+` WHERE q.id=?`, now.UnixMilli(), id), adapters, now)
	if err != nil {
		return nil, err
	}
	linked, err := r.linkQueueAsks([]QueueRow{row})
	if err != nil {
		return nil, err
	}
	return &linked[0], nil
}

func queueRowIsHistorical(row QueueRow, now time.Time) bool {
	if row.Status == "delivered" || row.Status == "canceled" {
		return true
	}
	return row.Status == "dead" && row.DeadAt <= now.Add(-deadReviewWindow).UnixMilli()
}

func queueEvidence(row QueueRow, recorded surface.DeliveryEvidence) surface.DeliveryEvidence {
	if recorded != "" {
		return recorded
	}
	if row.Status == "dead" && strings.HasPrefix(row.LastError, "delivery outcome is unknown") {
		return surface.EvidenceUnknown
	}
	return QueueStatusEvidence(row.Status)
}

func QueueStatusEvidence(status string) surface.DeliveryEvidence {
	switch status {
	case "pending", "inflight":
		return surface.EvidenceQueued
	case "delivered":
		return surface.EvidenceDelivered
	case "canceled":
		return surface.EvidenceCanceled
	case "dead":
		return surface.EvidenceFailed
	default:
		return ""
	}
}

const queueRefusedRow = `refused=1 AND status IN ('pending','inflight')`

// A host's refusal of an unproven token reads "<prefix>Host X doesn't know
// this host as a paired host. <fix>": the card's reason and action.
const (
	hostUnprovenPrefix = `delivery rejected [host not paired back]: `
	hostUnprovenBreak  = `. `
	hostUnprovenRow    = `last_error LIKE '` + hostUnprovenPrefix + `%' AND instr(last_error, '` + hostUnprovenBreak + `') > 0`
)

func (r *Registry) RetryMessage(id int64) error {
	var sessionID, message, hostRequest, source string
	_ = r.db.QueryRow(`SELECT session_id,message,host_request,COALESCE(source_session_id,'') FROM message_queue WHERE id=?`, id).Scan(&sessionID, &message, &hostRequest, &source)
	tx, err := r.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	res, err := tx.Exec(`UPDATE message_queue SET refused=0,status='pending',attempts=0,deferrals=0,deferred_since_ms=0,last_error='',available_at_ms=0,inflight_at_ms=0,dead_at_ms=0,delivered=0,updated_at=datetime('now') WHERE id=? AND status='dead'`, id)
	if err != nil {
		return err
	}
	if n, _ := res.RowsAffected(); n != 1 {
		return fmt.Errorf("queue item %d is not dead-lettered", id)
	}
	if err := retryQueuedDeliveryIntent(tx, id); err != nil {
		return err
	}
	if err := syncDeliveryAsksTx(tx, r.now()); err != nil {
		return err
	}
	if err := tx.Commit(); err != nil {
		return err
	}
	if hostRequest != "" {
		r.signalChange(ChangeHostDeliveries)
	}
	r.signalChange(ChangeMessages)
	_ = r.RecordHistory(HistoryEntry{Kind: "retry", SessionID: sessionID, SourceSessionID: source, QueueID: id, Message: message, Result: "scheduled"})
	return nil
}

type CanceledMessage struct {
	SessionID string
	Message   string
	Uploads   surface.Uploads
	source    string
}

func (r *Registry) CancelMessage(id int64) (CanceledMessage, error) {
	var canceled CanceledMessage
	err := r.deliveryWrite(func(tx *sql.Tx) error {
		err := tx.QueryRow(`UPDATE message_queue SET refused=0,status='canceled',updated_at=datetime('now') WHERE id=? AND status IN ('pending','dead') RETURNING session_id,message,uploads,COALESCE(source_session_id,'')`, id).Scan(&canceled.SessionID, &canceled.Message, &canceled.Uploads, &canceled.source)
		if errors.Is(err, sql.ErrNoRows) {
			return fmt.Errorf("queue item %d is not pending or dead-lettered", id)
		}
		return err
	})
	if err != nil {
		return CanceledMessage{}, err
	}
	r.signalChange(ChangeMessages)
	_ = r.RecordHistory(HistoryEntry{Kind: "canceled", SessionID: canceled.SessionID, SourceSessionID: canceled.source, QueueID: id, Message: canceled.Message, Result: "removed from delivery queue"})
	return canceled, nil
}

func (r *Registry) PendingSenders(sessionID string) ([]string, error) {
	rows, err := r.read.Query(`SELECT DISTINCT source_session_id FROM message_queue WHERE session_id=? AND status IN ('pending','inflight') AND status='pending' ORDER BY source_session_id`, sessionID)
	if err != nil {
		return nil, err
	}
	return appendRows(nil, rows, func(row rowScanner) (string, error) {
		var source string
		err := row.Scan(&source)
		return source, err
	})
}

// Nil senders cancels every pending message; otherwise only those the named
// senders queued ("" for none), decided in the same write as the cancel.
func (r *Registry) CancelMessagesForSession(sessionID string, senders []string) (int64, error) {
	only, err := json.Marshal(senders)
	if err != nil {
		return 0, err
	}
	all := senders == nil
	tx, err := r.db.Begin()
	if err != nil {
		return 0, err
	}
	defer tx.Rollback()
	const from = ` AND (? OR source_session_id IN (SELECT value FROM json_each(?)))`
	rows, err := tx.Query(`SELECT id,message,COALESCE(source_session_id,'') FROM message_queue WHERE session_id=? AND status IN ('pending','inflight') AND status='pending'`+from, sessionID, all, string(only))
	if err != nil {
		return 0, err
	}
	pending, err := appendRows(nil, rows, func(row rowScanner) (HistoryEntry, error) {
		var id int64
		var message, source string
		err := row.Scan(&id, &message, &source)
		return HistoryEntry{Kind: "canceled", SessionID: sessionID, SourceSessionID: source, QueueID: id, Message: message, Result: "removed from pending queue"}, err
	})
	if err != nil {
		return 0, err
	}
	res, err := tx.Exec(`UPDATE message_queue SET refused=0,status='canceled',updated_at=datetime('now') WHERE session_id=? AND status='pending'`+from, sessionID, all, string(only))
	if err != nil {
		return 0, err
	}
	count, err := res.RowsAffected()
	if err != nil {
		return 0, err
	}
	if err := syncDeliveryAsksTx(tx, r.now()); err != nil {
		return 0, err
	}
	if err := tx.Commit(); err != nil {
		return 0, err
	}
	if count > 0 {
		r.signalChange(ChangeMessages)
	}
	for _, entry := range pending {
		_ = r.RecordHistory(entry)
	}
	return count, nil
}
