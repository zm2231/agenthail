package registry

import (
	"database/sql"
	"errors"
	"time"
)

// DeliveryKeyUsed reports a message queued under the key, or one that
// carried the key's message for it, as CoverDeliveryKeys records.
func (r *Registry) DeliveryKeyUsed(deliveryKey string) (bool, error) {
	return r.readExists(`SELECT EXISTS(SELECT 1 FROM message_queue WHERE delivery_key=?1 AND delivery_key!='') OR EXISTS(SELECT 1 FROM delivery_keys_covered WHERE delivery_key=?1)`, deliveryKey)
}

// CoverDeliveryKeys records that the message queued under coveredBy carried
// the messages of keys, so none of them is queued on its own afterwards.
func (r *Registry) CoverDeliveryKeys(coveredBy string, keys []string, at time.Time) error {
	tx, err := r.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	for _, key := range keys {
		if _, err := tx.Exec(`INSERT OR IGNORE INTO delivery_keys_covered(delivery_key, covered_by, covered_at_ms) VALUES (?,?,?)`, key, coveredBy, at.UnixMilli()); err != nil {
			return err
		}
	}
	return tx.Commit()
}

// DeliveryKeyStands reports a message queued under the key that was not withdrawn before delivery.
func (r *Registry) DeliveryKeyStands(deliveryKey string) (bool, error) {
	return r.readExists(`SELECT EXISTS(SELECT 1 FROM message_queue WHERE delivery_key=? AND delivery_key!='' AND status!='canceled')`, deliveryKey)
}

func (r *Registry) CancelPendingByKey(deliveryKey string) (bool, error) {
	if deliveryKey == "" {
		return false, nil
	}
	var id int64
	var sessionID, message, source string
	err := r.db.QueryRow(`SELECT id,session_id,message,COALESCE(source_session_id,'') FROM message_queue WHERE delivery_key=? AND status='pending'`, deliveryKey).Scan(&id, &sessionID, &message, &source)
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
	_ = r.RecordHistory(HistoryEntry{Kind: "canceled", SessionID: sessionID, SourceSessionID: source, QueueID: id, Message: message, Result: "no longer needed"})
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
