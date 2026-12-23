package daemonapi

const LedgerAcceptOwnerPath = "/api/v1/ledger/accept-owner"

// Without File, the daemon writes the set-aside file and changes nothing else; with the File it answered, it goes ahead.
type LedgerAcceptOwnerRequest struct {
	ProjectKey string `json:"projectKey"`
	File       string `json:"file,omitempty"`
}

type LedgerAcceptOwnerResult struct {
	ProjectKey string `json:"projectKey"`
	OwnerName  string `json:"ownerName"`
	First      int64  `json:"firstPosition"`
	Events     int    `json:"events"`
	Resent     int    `json:"resent"`
	File       string `json:"file"`
	Done       bool   `json:"done"`
}
