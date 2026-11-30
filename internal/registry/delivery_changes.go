package registry

import (
	"strings"
)

var deliveryIntentStatuses = []DeliveryIntentStatus{DeliveryIntentSubmitted, DeliveryIntentSent, DeliveryIntentQueued, DeliveryIntentDelivered, DeliveryIntentUnknown, DeliveryIntentFailed, DeliveryIntentHeld}

// DeliveryChange is a delivery as one write left it. Signature differs for
// every state an app shows, so two reads of the same write compare equal.
type DeliveryChange struct {
	ID              int64
	TargetSessionID string
	Signature       string
	UpdatedAt       string
}

// DeliveryChangesSince lists the deliveries written at or after since, a
// DeliveryWatermark, for every target.
func (r *Registry) DeliveryChangesSince(since string) ([]DeliveryChange, error) {
	return deliveryChangesSince(r.followers, since, "")
}

func (r *Registry) SessionDeliveryChangesSince(since, targetSessionID string) ([]DeliveryChange, error) {
	return deliveryChangesSince(r.read, since, targetSessionID)
}

func deliveryChangesSince(q rowQuerier, since, targetSessionID string) ([]DeliveryChange, error) {
	args := make([]any, 0, len(deliveryIntentStatuses)+2)
	for _, status := range deliveryIntentStatuses {
		args = append(args, status)
	}
	args = append(args, since)
	query := `SELECT id,target_session_id,concat_ws(char(31),id,status,evidence,failure,provider_key,retries,held_at_ms,accepted_at_ms,updated_at),updated_at FROM delivery_intents WHERE status IN (?` + strings.Repeat(",?", len(deliveryIntentStatuses)-1) + `) AND updated_at>=?`
	if targetSessionID != "" {
		query += ` AND target_session_id=?`
		args = append(args, targetSessionID)
	}
	return queryRows(q, []DeliveryChange{}, func(row rowScanner) (DeliveryChange, error) {
		var change DeliveryChange
		err := row.Scan(&change.ID, &change.TargetSessionID, &change.Signature, &change.UpdatedAt)
		return change, err
	}, query, args...)
}

func (r *Registry) DeliveryWatermark() (string, error) {
	var watermark string
	err := r.followers.QueryRow(`SELECT COALESCE(MAX(updated_at),'') FROM delivery_intents`).Scan(&watermark)
	return watermark, err
}
