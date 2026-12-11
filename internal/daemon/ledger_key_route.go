package daemon

import (
	"bytes"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"strings"

	"github.com/zm2231/agenthail/internal/ledgerkey"
)

// ledgerProjectRoute lets a caller name a ledger by its project's name or by
// the id the snapshot lists its project under: the server turns either into
// the project's ledger key before the route reads projectKey. A ledger key
// passes through unchanged, and so does every paired host's request, which
// already speaks ledger keys. A name no ledger answers to is refused, except
// in a write naming a session: the handler then also takes the ledgers that
// session captures into.
func (d *Daemon) ledgerProjectRoute(next http.HandlerFunc) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		if hostID, isHost := requestingHost(r.Context()); isHost && hostID != "" {
			next(w, r)
			return
		}
		if r.Method == http.MethodGet {
			query := r.URL.Query()
			key, err := d.ledgerKeyNamed(query.Get("projectKey"), false)
			if err != nil {
				writeLedgerKeyError(w, err)
				return
			}
			if key != query.Get("projectKey") {
				query.Set("projectKey", key)
				r.URL.RawQuery = query.Encode()
			}
			next(w, r)
			return
		}
		if r.Method != http.MethodPost {
			next(w, r)
			return
		}
		body, err := io.ReadAll(http.MaxBytesReader(w, r.Body, apiRequestBodyLimit))
		if err != nil {
			writeAPIError(w, http.StatusBadRequest, "invalid_request", err.Error())
			return
		}
		var fields map[string]json.RawMessage
		var named, sessionID string
		if json.Unmarshal(body, &fields) == nil && json.Unmarshal(fields["projectKey"], &named) == nil && named != "" {
			_ = json.Unmarshal(fields["sessionId"], &sessionID)
			key, err := d.ledgerKeyNamed(named, strings.TrimSpace(sessionID) != "")
			if err != nil {
				writeLedgerKeyError(w, err)
				return
			}
			if key != named {
				fields["projectKey"], _ = json.Marshal(key)
				body, _ = json.Marshal(fields)
			}
		}
		r.Body = io.NopCloser(bytes.NewReader(body))
		r.ContentLength = int64(len(body))
		next(w, r)
	}
}

func (d *Daemon) ledgerKeyNamed(name string, unknownPasses bool) (string, error) {
	if name == "" {
		return name, nil
	}
	key, err := ledgerkey.Resolve(d.Registry, d.ledgerStore(), d.hostIdentity().ID, name)
	var refusal *ledgerkey.Refusal
	if unknownPasses && errors.As(err, &refusal) && refusal.Code == ledgerkey.CodeUnknown {
		return name, nil
	}
	return key, err
}

func writeLedgerKeyError(w http.ResponseWriter, err error) {
	var refusal *ledgerkey.Refusal
	switch {
	case errors.As(err, &refusal) && refusal.Code == ledgerkey.CodeAmbiguous:
		writeAPIError(w, http.StatusBadRequest, refusal.Code, refusal.Message+".")
	case errors.As(err, &refusal):
		writeAPIError(w, http.StatusNotFound, refusal.Code, refusal.Message+".")
	default:
		writeAPIError(w, http.StatusInternalServerError, "projects_unavailable", err.Error())
	}
}
