package daemon

import (
	"crypto/sha256"
	"crypto/subtle"
	"encoding/hex"
	"encoding/json"
	"net/http"

	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/surface"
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
	approval, found, err := d.Registry.Approval(id)
	if err != nil {
		writeAPIError(w, http.StatusInternalServerError, "registry_error", err.Error())
		return
	}
	var request pairingChange
	if found && approval.SessionID == surface.PersonSessionID && approval.API == daemonapi.PersonActionPairing {
		_ = json.Unmarshal(approval.Payload, &request)
	}
	want, _ := hex.DecodeString(request.ClaimHash)
	got := sha256.Sum256([]byte(claim))
	if len(want) != sha256.Size || subtle.ConstantTimeCompare(got[:], want) != 1 {
		writeAPIError(w, http.StatusNotFound, "not_found", "No ask "+id+" was raised for this claim.")
		return
	}
	status := approval.Status
	if status == "" {
		status = "pending"
	}
	writeDashboardJSON(w, http.StatusOK, map[string]string{"status": status, "result": approval.Result})
}
