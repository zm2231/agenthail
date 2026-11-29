package registry

import "encoding/json"

// WaitHolder is read from the waiting session's published row, where the daemon's needs-you rule settled it.
type WaitHolder struct {
	SessionID string `json:"heldBy"`
	Name      string `json:"heldByName"`
}

func (r *Registry) WaitHolder(sessionID string) (WaitHolder, error) {
	stored, found, err := r.CatalogProjection(sessionID)
	if err != nil || !found || stored == "" {
		return WaitHolder{}, err
	}
	var holder WaitHolder
	if err := json.Unmarshal([]byte(stored), &holder); err != nil {
		return WaitHolder{}, err
	}
	return holder, nil
}
