package registry

import (
	"database/sql"
	"errors"
)

func (r *Registry) DeliveryKeyUsed(deliveryKey string) (bool, error) {
	return r.readExists(`SELECT EXISTS(SELECT 1 FROM message_queue WHERE delivery_key=? AND delivery_key!='')`, deliveryKey)
}

// DeliveryKeyStands reports a message queued under the key that was not withdrawn before delivery.
func (r *Registry) DeliveryKeyStands(deliveryKey string) (bool, error) {
	return r.readExists(`SELECT EXISTS(SELECT 1 FROM message_queue WHERE delivery_key=? AND delivery_key!='' AND status!='canceled')`, deliveryKey)
}

// NewestQueuedKey is the delivery key of the newest message queued to the session and not withdrawn, "" when it has none or none had a key.
func (r *Registry) NewestQueuedKey(sessionID string) (string, error) {
	var key string
	err := r.read.QueryRow(`SELECT delivery_key FROM message_queue WHERE session_id=? AND status!='canceled' ORDER BY id DESC LIMIT 1`, sessionID).Scan(&key)
	if errors.Is(err, sql.ErrNoRows) {
		return "", nil
	}
	return key, err
}

func (r *Registry) CancelPendingByKey(deliveryKey string) (bool, error) {
	if deliveryKey == "" {
		return false, nil
	}
	var id int64
	var sessionID, message string
	err := r.db.QueryRow(`SELECT id,session_id,message FROM message_queue WHERE delivery_key=? AND status='pending'`, deliveryKey).Scan(&id, &sessionID, &message)
	if errors.Is(err, sql.ErrNoRows) {
		return false, nil
	}
	if err != nil {
		return false, err
	}
	canceled := false
	err = r.deliveryWrite(func(tx *sql.Tx) error {
		res, err := tx.Exec(`UPDATE message_queue SET refused=0,status='canceled',updated_at=datetime('now') WHERE id=? AND status='pending'`, id)
		if err != nil {
			return err
		}
		n, _ := res.RowsAffected()
		canceled = n == 1
		return nil
	})
	if err != nil || !canceled {
		return false, err
	}
	r.signalChange(ChangeMessages)
	_ = r.RecordHistory(HistoryEntry{Kind: "canceled", SessionID: sessionID, QueueID: id, Message: message, Result: "no longer needed"})
	return true, nil
}

func (r *Registry) PendingKeysWithPrefix(prefix string) ([]string, error) {
	rows, err := r.read.Query(`SELECT delivery_key FROM message_queue WHERE status='pending' AND substr(delivery_key,1,length(?1))=?1`, prefix)
	if err != nil {
		return nil, err
	}
	return appendRows(nil, rows, func(row rowScanner) (string, error) {
		var key string
		return key, row.Scan(&key)
	})
}
