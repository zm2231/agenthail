package daemon

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"maps"
	"net/http"
	"reflect"
	"slices"
	"strconv"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/ledgerkey"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

type ledgerGoalRequest struct {
	ProjectKey string `json:"projectKey"`
	SessionID  string `json:"sessionId"`
	Name       string `json:"name"`
}

type ledgerGoalResponse struct {
	Goal    ledger.Goal `json:"goal"`
	Created bool        `json:"created"`
}

func (d *Daemon) attachLedger(reg *registry.Registry) {
	d.ledger = ledger.NewCachedStore(reg.WriteDB(), reg.ReadDB())
	d.ledgerHub = newLedgerChangeHub(ledgerChangeWait, d.ledgerVersion, func(format string, args ...any) { d.log.Printf(format, args...) })
	d.ledger.OnChange(func(key string) {
		d.ledgerHub.changed(key)
		d.wakeLedgerAsks(key)
		d.republishHeldWork()
		d.decisions.poke()
		d.embedder.poke(key)
	})
	d.ledger.OnRecord(d.wakeLedgerOwner)
}

func (d *Daemon) ledgerStore() *ledger.Store {
	return d.ledger
}

func decodeLedgerWrite(w http.ResponseWriter, r *http.Request, into any) bool {
	if r.Method != http.MethodPost {
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use POST for this endpoint.")
		return false
	}
	body, err := io.ReadAll(http.MaxBytesReader(w, r.Body, apiRequestBodyLimit))
	if err != nil {
		writeAPIError(w, http.StatusBadRequest, "invalid_json", err.Error())
		return false
	}
	return decodeLedgerBody(w, body, into)
}

func decodeLedgerBody(w http.ResponseWriter, body []byte, into any) bool {
	err := decodeStrictJSON(body, into)
	if key, unknown := unknownJSONKey(err); unknown {
		writeAPIError(w, http.StatusBadRequest, ledgerUnknownKeyCode, unknownLedgerKey(body, into, key))
		return false
	}
	if err != nil {
		writeAPIError(w, http.StatusBadRequest, "invalid_json", err.Error())
		return false
	}
	return true
}

const (
	ledgerUnknownKeyCode    = "unknown_key"
	ledgerOwnerOutdatedCode = "ledger_owner_outdated"
)

func decodeStrictJSON(body []byte, into any) error {
	decoder := json.NewDecoder(bytes.NewReader(body))
	decoder.DisallowUnknownFields()
	if err := decoder.Decode(into); err != nil {
		return err
	}
	if err := decoder.Decode(&struct{}{}); !errors.Is(err, io.EOF) {
		if err == nil {
			return errors.New("multiple JSON values are not allowed")
		}
		return err
	}
	return nil
}

func unknownJSONKey(err error) (string, bool) {
	if err == nil {
		return "", false
	}
	quoted, found := strings.CutPrefix(err.Error(), "json: unknown field ")
	if !found {
		return "", false
	}
	key, unquoteErr := strconv.Unquote(quoted)
	return key, unquoteErr == nil
}

func unknownLedgerKey(body []byte, into any, key string) string {
	var top map[string]json.RawMessage
	if _, work := into.(*ledger.WorkRequest); work && json.Unmarshal(body, &top) == nil {
		var action ledger.WorkAction
		_ = json.Unmarshal(top["action"], &action)
		var misplaced []string
		for _, name := range slices.Sorted(maps.Keys(top)) {
			if path := action.NestedKey(name); path != "" {
				misplaced = append(misplaced, fmt.Sprintf("%q as %s", name, path))
			}
		}
		if len(misplaced) > 0 {
			return fmt.Sprintf("Unknown keys at the top of the request: a work %s takes %s.", action, strings.Join(misplaced, ", "))
		}
	}
	return fmt.Sprintf("Unknown key %q.", key)
}

func (d *Daemon) knownLedgerSession(w http.ResponseWriter, r *http.Request, sessionID string) bool {
	if sessionID == "" {
		writeAPIError(w, http.StatusBadRequest, "invalid_request", "sessionId is required: the calling session, or "+surface.PersonSessionID+" for the person.")
		return false
	}
	if ledgerProxiedBy(r) != "" {
		return true
	}
	if _, err := d.Registry.Session(sessionID); err != nil {
		writeAPIError(w, http.StatusNotFound, "session_not_found", "No session "+sessionID+" in this Agenthail.")
		return false
	}
	return true
}

func (d *Daemon) knownLedgerProject(w http.ResponseWriter, r *http.Request, key, sessionID string) bool {
	if key == "" {
		writeAPIError(w, http.StatusBadRequest, "invalid_request", "projectKey is required.")
		return false
	}
	if ledgerProxiedBy(r) != "" {
		if owner, _, err := d.ledgerStore().Owner(key); err != nil || owner != d.hostIdentity().ID {
			writeAPIError(w, http.StatusConflict, "refused", "This host does not own the ledger for "+key+".")
			return false
		}
		return true
	}
	known, err := d.ledgerProjectKnown(key, sessionID)
	if err != nil {
		writeAPIError(w, http.StatusInternalServerError, "projects_unavailable", err.Error())
		return false
	}
	if !known {
		writeAPIError(w, http.StatusNotFound, ledgerkey.CodeUnknown, ledgerkey.Unknown(key).Message+".")
	}
	return known
}

func (d *Daemon) ledgerProjectKnown(key, sessionID string) (bool, error) {
	projects, err := d.Registry.ListProjects()
	if err != nil {
		return false, err
	}
	for _, p := range projects {
		if p.Key == key || p.Added && registry.LedgerProjectKey(p.ID) == key {
			return true, nil
		}
	}
	if session, err := d.Registry.Session(sessionID); err == nil {
		targets, _, err := d.ledgerTargets(d.ledgerStore(), *session)
		if err != nil {
			return false, err
		}
		for _, target := range targets {
			if target.key == key {
				return true, nil
			}
		}
	}
	return d.Registry.LocalCatalogProjectKey(key)
}

func writeLedgerError(w http.ResponseWriter, err error) {
	writeActionResult(w, actionResult{}, ledgerActionError(err))
}

func ledgerActionError(err error) error {
	var refusal *ledger.Refusal
	if errors.As(err, &refusal) {
		return actionFailed(http.StatusConflict, "refused", refusal.Reason)
	}
	return actionFailed(http.StatusInternalServerError, "ledger_write_failed", err.Error())
}

func (d *Daemon) apiLedgerGoalHandler(w http.ResponseWriter, r *http.Request) {
	var req ledgerGoalRequest
	if !decodeLedgerWrite(w, r, &req) || !d.knownLedgerSession(w, r, req.SessionID) || !d.knownLedgerProject(w, r, req.ProjectKey, req.SessionID) {
		return
	}
	goal, created, err := d.ledgerStore().EnsureGoal(req.ProjectKey, req.Name, req.SessionID)
	if err != nil {
		writeLedgerError(w, err)
		return
	}
	writeDashboardJSON(w, http.StatusOK, ledgerGoalResponse{Goal: goal, Created: created})
}

func (d *Daemon) apiLedgerWorkHandler(w http.ResponseWriter, r *http.Request) {
	var req ledger.WorkRequest
	if !decodeLedgerWrite(w, r, &req) || !d.knownLedgerSession(w, r, req.SessionID) || !d.knownLedgerProject(w, r, req.ProjectKey, req.SessionID) {
		return
	}
	if to := strings.TrimSpace(req.Handoff.To); to != "" && !d.knownLedgerSession(w, r, to) {
		return
	}
	var similar []ledger.SimilarItem
	if req.Action == ledger.WorkAdd {
		var hold bool
		if similar, hold = d.similarToAdd(r.Context(), req); hold {
			writeAPIError(w, http.StatusConflict, "similar_items", similarHoldMessage(similar))
			return
		}
	}
	result, err := d.ledgerStore().Work(req, time.Now())
	if err != nil {
		writeLedgerError(w, err)
		return
	}
	result.Similar = similar
	writeDashboardJSON(w, http.StatusOK, result)
}

func (d *Daemon) apiLedgerImportHandler(w http.ResponseWriter, r *http.Request) {
	var req ledger.WorkImportRequest
	if !decodeLedgerWrite(w, r, &req) || !d.knownLedgerSession(w, r, req.SessionID) || !d.knownLedgerProject(w, r, req.ProjectKey, req.SessionID) {
		return
	}
	result, err := d.ledgerStore().ImportWork(req, time.Now())
	if err != nil {
		writeLedgerError(w, err)
		return
	}
	writeDashboardJSON(w, http.StatusOK, result)
}

type ledgerAttachBody struct {
	ledger.AttachRequest
	Fragments []ledger.AttachRequest `json:"fragments,omitempty"`
}

func (d *Daemon) apiLedgerAttachHandler(w http.ResponseWriter, r *http.Request) {
	var body ledgerAttachBody
	if !decodeLedgerWrite(w, r, &body) || !d.knownLedgerSession(w, r, body.SessionID) || !d.knownLedgerProject(w, r, body.ProjectKey, body.SessionID) {
		return
	}
	req := body.AttachRequest
	if len(body.Fragments) > 0 {
		if !reflect.DeepEqual(req, ledger.AttachRequest{ProjectKey: req.ProjectKey, SessionID: req.SessionID}) {
			writeAPIError(w, http.StatusBadRequest, "invalid_request", "Give the fragments, or one attach, not both.")
			return
		}
		result, err := d.ledgerStore().AttachEach(req.ProjectKey, req.SessionID, body.Fragments)
		if err != nil {
			writeLedgerError(w, err)
			return
		}
		writeDashboardJSON(w, http.StatusOK, result)
		return
	}
	result, err := d.ledgerStore().Attach(req)
	if err != nil {
		writeLedgerError(w, err)
		return
	}
	writeDashboardJSON(w, http.StatusOK, result)
}
