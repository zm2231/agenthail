package registry

import (
	"database/sql"
	"encoding/json"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
)

func init() {
	registerMigration("2026-12-02-zz-a-reply-in-chat-answers-the-question", createAskChatReplies)
}

const askChatRepliesSchema = `CREATE TABLE IF NOT EXISTS ask_chat_replies (
	ask_id TEXT NOT NULL REFERENCES asks(id) ON DELETE CASCADE,
	delivery_id INTEGER NOT NULL,
	message TEXT NOT NULL DEFAULT '',
	PRIMARY KEY(ask_id, delivery_id)
) WITHOUT ROWID`

func createAskChatReplies(tx *sql.Tx) error {
	_, err := tx.Exec(askChatRepliesSchema)
	return err
}

const AskAnsweredInChat = "chat"

type ChatReplyMark struct{ asks string }

func (r *Registry) MarkChatReply(sessionID string) (ChatReplyMark, error) {
	var mark ChatReplyMark
	err := r.db.QueryRow(`SELECT COALESCE(json_group_array(id),'[]') FROM asks WHERE session_id=? AND state=? AND origin=? AND routed_to=?`,
		sessionID, AskOpen, AskOriginAgent, AskToPerson).Scan(&mark.asks)
	return mark, err
}

func (r *Registry) LinkChatReply(sessionID string, deliveryID int64, mark ChatReplyMark, message string) (int64, error) {
	if deliveryID <= 0 || mark.asks == "" {
		return 0, nil
	}
	result, err := r.db.Exec(`INSERT OR IGNORE INTO ask_chat_replies(ask_id,delivery_id,message) SELECT id,?,? FROM asks WHERE id IN (SELECT value FROM json_each(?)) AND session_id=? AND state=? AND origin=? AND routed_to=?`,
		deliveryID, message, mark.asks, sessionID, AskOpen, AskOriginAgent, AskToPerson)
	if err != nil {
		return 0, err
	}
	return result.RowsAffected()
}

type AnsweredInChat struct {
	Ask       Ask
	MessageID string
}

// A link whose message failed, was cancelled or was dead-lettered is dropped and its ask stays open.
func (r *Registry) AnswerAsksInChat(at time.Time) ([]AnsweredInChat, error) {
	tx, err := r.db.Begin()
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()
	rows, err := tx.Query(`SELECT c.ask_id,c.delivery_id,a.state,COALESCE(i.status,''),COALESCE(i.evidence,''),COALESCE(i.uuid,''),CASE WHEN c.message<>'' THEN c.message ELSE COALESCE(i.message,'') END,COALESCE(q.status,'') FROM ask_chat_replies c JOIN asks a ON a.id=c.ask_id LEFT JOIN delivery_intents i ON i.id=c.delivery_id LEFT JOIN message_queue q ON q.id=i.queue_id AND i.queue_id>0 ORDER BY c.delivery_id`)
	if err != nil {
		return nil, err
	}
	type link struct {
		askID, state, status, evidence, uuid, message, queued string
		deliveryID                                            int64
	}
	var links []link
	for rows.Next() {
		var l link
		if err := rows.Scan(&l.askID, &l.deliveryID, &l.state, &l.status, &l.evidence, &l.uuid, &l.message, &l.queued); err != nil {
			rows.Close()
			return nil, err
		}
		links = append(links, l)
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return nil, err
	}
	var closed []string
	messages := map[string]string{}
	for _, l := range links {
		status := DeliveryIntentStatus(l.status)
		if status == DeliveryIntentSent && l.evidence == string(surface.EvidenceTransportAccepted) {
			status = DeliveryIntentSubmitted
		}
		switch status {
		case DeliveryIntentQueued, DeliveryIntentSubmitted, DeliveryIntentHeld, DeliveryIntentUnknown:
			if l.state == AskOpen && l.queued != "canceled" && l.queued != "dead" {
				continue
			}
		case DeliveryIntentSent, DeliveryIntentDelivered:
			if l.state != AskOpen {
				break
			}
			encoded, err := json.Marshal(AskAnswer{Note: l.message})
			if err != nil {
				return nil, err
			}
			result, err := tx.Exec(`UPDATE asks SET state=?,answer_json=?,answered_by=?,answered_via=?,answered_at_ms=?,applied_at_ms=?,apply_status=?,apply_id=? WHERE id=? AND state=?`,
				AskAnswered, string(encoded), AskToPerson, AskAnsweredInChat, at.UnixMilli(), at.UnixMilli(), l.status, l.uuid, l.askID, AskOpen)
			if err != nil {
				return nil, err
			}
			if n, _ := result.RowsAffected(); n == 1 {
				closed = append(closed, l.askID)
				messages[l.askID] = l.uuid
			}
			if _, err := tx.Exec(`DELETE FROM ask_chat_replies WHERE ask_id=?`, l.askID); err != nil {
				return nil, err
			}
			continue
		}
		if _, err := tx.Exec(`DELETE FROM ask_chat_replies WHERE ask_id=? AND delivery_id=?`, l.askID, l.deliveryID); err != nil {
			return nil, err
		}
	}
	if err := tx.Commit(); err != nil {
		return nil, err
	}
	answered := make([]AnsweredInChat, 0, len(closed))
	for _, id := range closed {
		ask, found, err := r.Ask(id)
		if err != nil {
			return answered, err
		}
		if found {
			answered = append(answered, AnsweredInChat{Ask: ask, MessageID: messages[id]})
		}
	}
	return answered, nil
}
