package registry

import (
	"database/sql"
	"fmt"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
	_ "modernc.org/sqlite"
)

type QueuedMessage struct {
	surface.TurnOptions
	ID              int64
	SessionID       string
	Message         string
	Model           string
	SourceSessionID string
	Attempts        int
	RelayHops       int
	Operation       QueueOperation
	BusyDelivery    string
	Author          surface.Author
	Uploads         surface.Uploads
	PersonName      string
	HolderPID       int
	HolderStart     string
	QueuedAt        time.Time
}

const (
	maxHistoryText = 16 * 1024
	maxHistoryRows = 2000
)

const HistoryOperationSteer QueueOperation = "steer"

// answerableKinds hold, for a message or steer, the provider key the receiver took it as in result.
const answerableKinds = `'sent','delivered','transport-accepted','control-accepted'`

type HistoryEntry struct {
	ID              int64                    `json:"id"`
	CreatedAt       string                   `json:"createdAt"`
	Kind            string                   `json:"kind"`
	SessionID       string                   `json:"sessionId,omitempty"`
	SourceSessionID string                   `json:"sourceSessionId,omitempty"`
	RouteID         int64                    `json:"routeId,omitempty"`
	QueueID         int64                    `json:"queueId,omitempty"`
	CompletionID    string                   `json:"completionId,omitempty"`
	Message         string                   `json:"message,omitempty"`
	Result          string                   `json:"result,omitempty"`
	Error           string                   `json:"error,omitempty"`
	Evidence        surface.DeliveryEvidence `json:"evidence,omitempty"`
	Operation       QueueOperation           `json:"operation,omitempty"`
	SendTrace
}

// SendTrace is the route a send ended on and the Remote Control id its session
// held when that route was chosen.
type SendTrace struct {
	SendRoute string `json:"sendRoute,omitempty"`
	Bridge    string `json:"bridge,omitempty"`
}

func boundHistoryText(value string) string {
	if len(value) <= maxHistoryText {
		return value
	}
	return value[:maxHistoryText] + "\n[truncated]"
}

type historyWriter interface {
	Exec(query string, args ...any) (sql.Result, error)
}

func (r *Registry) RecordHistory(entry HistoryEntry) error {
	return recordHistory(r.db, entry)
}

func recordHistory(w historyWriter, entry HistoryEntry) error {
	if entry.Kind == "" {
		return fmt.Errorf("history kind is required")
	}
	res, err := w.Exec(`INSERT INTO delivery_history(kind,session_id,source_session_id,route_id,queue_id,completion_id,message,result,error,operation,send_route,bridge) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,COALESCE(NULLIF(?10,''),(SELECT operation FROM message_queue WHERE id=?5 AND ?5>0),''),?11,?12)`,
		entry.Kind, entry.SessionID, entry.SourceSessionID, entry.RouteID, entry.QueueID, entry.CompletionID,
		boundHistoryText(entry.Message), boundHistoryText(entry.Result), boundHistoryText(entry.Error), entry.Operation, entry.SendRoute, entry.Bridge)
	if err != nil {
		return err
	}
	if id, idErr := res.LastInsertId(); idErr == nil {
		_, _ = w.Exec(`DELETE FROM delivery_history WHERE id <= ?`, id-maxHistoryRows)
	}
	return nil
}

func (r *Registry) MarkHistoryAnswered(sessionID, providerKey, completionID string) error {
	if sessionID == "" || providerKey == "" || completionID == "" {
		return fmt.Errorf("an answered send needs its session, provider key and completion")
	}
	_, err := r.db.Exec(`UPDATE delivery_history SET completion_id=? WHERE session_id=? AND result=? AND completion_id='' AND kind IN (`+answerableKinds+`) AND operation IN (?,?)`, completionID, sessionID, providerKey, QueueOperationMessage, HistoryOperationSteer)
	return err
}

func (r *Registry) ListHistory(limit int, sessionID string) ([]HistoryEntry, error) {
	if limit <= 0 {
		limit = 50
	}
	if limit > 200 {
		limit = 200
	}
	query := `SELECT h.id,h.created_at,h.kind,h.session_id,h.source_session_id,h.route_id,h.queue_id,h.completion_id,h.message,h.result,h.error,h.operation,h.send_route,h.bridge FROM delivery_history h`
	args := []any{}
	if sessionID != "" {
		query += ` WHERE h.session_id=? OR h.source_session_id=?`
		args = append(args, sessionID, sessionID)
	}
	query += ` ORDER BY h.id DESC LIMIT ?`
	args = append(args, limit)
	rows, err := r.read.Query(query, args...)
	if err != nil {
		return nil, err
	}
	return appendRows(make([]HistoryEntry, 0), rows, scanHistoryEntry)
}

func scanHistoryEntry(row rowScanner) (HistoryEntry, error) {
	var entry HistoryEntry
	err := row.Scan(&entry.ID, &entry.CreatedAt, &entry.Kind, &entry.SessionID, &entry.SourceSessionID, &entry.RouteID, &entry.QueueID, &entry.CompletionID, &entry.Message, &entry.Result, &entry.Error, &entry.Operation, &entry.SendRoute, &entry.Bridge)
	entry.Evidence = historyEvidence(entry)
	return entry, err
}

func (r *Registry) ListHistoryPage(limit int, beforeID int64, kind, queryText string) ([]HistoryEntry, bool, error) {
	if limit <= 0 {
		limit = 25
	}
	if limit > 100 {
		limit = 100
	}
	query := `SELECT h.id,h.created_at,h.kind,h.session_id,h.source_session_id,h.route_id,h.queue_id,h.completion_id,h.message,h.result,h.error,h.operation,h.send_route,h.bridge FROM delivery_history h`
	args := []any{}
	conditions := []string{}
	if beforeID > 0 {
		conditions = append(conditions, `h.id < ?`)
		args = append(args, beforeID)
	}
	if kind != "" {
		conditions = append(conditions, `h.kind = ?`)
		args = append(args, kind)
	}
	if queryText != "" {
		conditions = append(conditions, `(h.kind LIKE ? ESCAPE '\' OR h.session_id LIKE ? ESCAPE '\' OR h.source_session_id LIKE ? ESCAPE '\' OR h.message LIKE ? ESCAPE '\' OR h.result LIKE ? ESCAPE '\' OR h.error LIKE ? ESCAPE '\' OR EXISTS (SELECT 1 FROM aliases a WHERE (a.session_id=h.session_id OR a.session_id=h.source_session_id) AND ('@' || a.name) LIKE ? ESCAPE '\') OR EXISTS (SELECT 1 FROM sessions s WHERE (s.id=h.session_id OR s.id=h.source_session_id) AND (s.surface || '/' || s.name) LIKE ? ESCAPE '\'))`)
		pattern := "%" + escapeLike(queryText) + "%"
		for range 8 {
			args = append(args, pattern)
		}
	}
	if len(conditions) > 0 {
		query += ` WHERE ` + strings.Join(conditions, ` AND `)
	}
	query += ` ORDER BY h.id DESC LIMIT ?`
	args = append(args, limit+1)
	rows, err := r.read.Query(query, args...)
	if err != nil {
		return nil, false, err
	}
	entries, err := appendRows(make([]HistoryEntry, 0, limit+1), rows, scanHistoryEntry)
	if err != nil {
		return nil, false, err
	}
	hasMore := len(entries) > limit
	if hasMore {
		entries = entries[:limit]
	}
	return entries, hasMore, nil
}

func historyEvidence(entry HistoryEntry) surface.DeliveryEvidence {
	switch entry.Kind {
	case "submitted":
		return surface.EvidenceSubmitted
	case "queued":
		return surface.EvidenceQueued
	case "peer_sent", "peer_received":
		return surface.EvidenceTransportAccepted
	case "peer_receipt":
		status := strings.ToLower(strings.TrimSpace(strings.SplitN(entry.Result, ":", 2)[0]))
		switch status {
		case "held":
			return surface.EvidenceHeld
		case "delivered", "received", "accepted":
			return surface.EvidenceDelivered
		case "denied", "failed", "rejected":
			return surface.EvidenceFailed
		default:
			return surface.EvidenceUnknown
		}
	case "sent", "delivered", "control-accepted", "transport-accepted":
		if entry.CompletionID != "" {
			return surface.EvidenceReplyObserved
		}
		if entry.Kind == "transport-accepted" {
			return surface.EvidenceTransportAccepted
		}
		return surface.EvidenceDelivered
	case "reply", "completed":
		return surface.EvidenceReplyObserved
	case "unknown", "ack-error":
		return surface.EvidenceUnknown
	case "failed", "peer_rejected", "control-failed":
		return surface.EvidenceFailed
	case "canceled":
		return surface.EvidenceCanceled
	default:
		return ""
	}
}

func (r *Registry) ListHistoryKinds() ([]string, error) {
	return queryRows(r.read, []string{}, scanString, `SELECT DISTINCT kind FROM delivery_history ORDER BY kind`)
}

// MessagedSince reports whether any of senders sent the session a message at or after since. History keeps whole
// seconds, so a message in the same second counts.
func (r *Registry) MessagedSince(sessionID string, senders []string, since time.Time) (bool, error) {
	if len(senders) == 0 {
		return false, nil
	}
	args := []any{since.UTC().Format(time.DateTime), sessionID}
	for _, sender := range senders {
		args = append(args, sender)
	}
	var found int
	err := r.read.QueryRow(`SELECT EXISTS (SELECT 1 FROM delivery_history WHERE created_at>=? AND session_id=?
		AND kind IN ('queued','transport-accepted','sent','delivered') AND source_session_id IN (?`+strings.Repeat(",?", len(senders)-1)+`))`, args...).Scan(&found)
	return found == 1, err
}

// LastMessagedAt is when any of senders last sent the session a message at or after since, to the second history keeps.
func (r *Registry) LastMessagedAt(sessionID string, senders []string, since time.Time) (time.Time, bool, error) {
	if len(senders) == 0 {
		return time.Time{}, false, nil
	}
	args := []any{since.UTC().Format(time.DateTime), sessionID}
	for _, sender := range senders {
		args = append(args, sender)
	}
	var last sql.NullString
	err := r.read.QueryRow(`SELECT MAX(created_at) FROM delivery_history WHERE created_at>=? AND session_id=?
		AND kind IN ('queued','transport-accepted','sent','delivered') AND source_session_id IN (?`+strings.Repeat(",?", len(senders)-1)+`)`, args...).Scan(&last)
	if err != nil || !last.Valid {
		return time.Time{}, false, err
	}
	at, err := time.ParseInLocation(time.DateTime, last.String, time.UTC)
	return at, err == nil, err
}
