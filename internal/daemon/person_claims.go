package daemon

import (
	"crypto/sha256"
	"crypto/subtle"
	"net/http"
)

// localApprovalHandler tells a caller outside every agent session how the
// person answered its ask. Only the caller holding the ask's claim may read
// it: the result can carry a pairing link, and any process can learn an ask's
// id.
func (d *Daemon) localApprovalHandler(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet {
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use GET for this endpoint.")
		return
	}
	if _, ok := localPeer(w, r); !ok {
		return
	}
	id, claim := r.URL.Query().Get("id"), r.URL.Query().Get("claim")
	held, _ := d.pairingClaims.Load(id)
	want, ok := held.([sha256.Size]byte)
	got := sha256.Sum256([]byte(claim))
	if !ok || subtle.ConstantTimeCompare(got[:], want[:]) != 1 {
		writeAPIError(w, http.StatusNotFound, "not_found", "No ask "+id+" was raised for this claim.")
		return
	}
	approval, found, err := d.Registry.Approval(id)
	if err != nil {
		writeAPIError(w, http.StatusInternalServerError, "registry_error", err.Error())
		return
	}
	if !found {
		d.pairingClaims.Delete(id)
		writeAPIError(w, http.StatusNotFound, "not_found", "Ask "+id+" is gone.")
		return
	}
	status := approval.Status
	if status == "" {
		status = "pending"
	} else {
		d.pairingClaims.Delete(id)
	}
	writeDashboardJSON(w, http.StatusOK, map[string]string{"status": status, "result": approval.Result})
}
