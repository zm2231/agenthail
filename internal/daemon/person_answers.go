package daemon

import (
	"bytes"
	"encoding/json"
	"io"
	"net/http"
	"slices"
	"strings"
)

var localAnswerActions = []string{"respond", dismissDecisionAction}

// localAnswerHandler takes the person's answers from their own programs on
// this machine, where the daemon names the caller; over the dashboard API the
// token every agent can read does not answer for the person.
func (d *Daemon) localAnswerHandler(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use POST for this endpoint.")
		return
	}
	if !d.fromThePerson(w, r, answerWrite) {
		return
	}
	body, err := io.ReadAll(io.LimitReader(r.Body, actionRequestBodyLimit+1))
	r.Body.Close()
	if err != nil {
		writeAPIError(w, http.StatusBadRequest, "invalid_request", "The action request is invalid.")
		return
	}
	var request struct {
		Action string `json:"action"`
	}
	if json.Unmarshal(body, &request) != nil || !slices.Contains(localAnswerActions, request.Action) {
		writeAPIError(w, http.StatusBadRequest, "invalid_request", "This socket takes only the respond and dismiss-decision actions.")
		return
	}
	r = localPersonRequest(r)
	r.Body = io.NopCloser(bytes.NewReader(body))
	d.actionsHTTPHandler(actionFormatAPIv1)(w, r)
}

func (d *Daemon) localAsksHandler(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use POST for this endpoint.")
		return
	}
	if !d.fromThePerson(w, r, answerWrite) {
		return
	}
	var request askHTTPRequest
	if err := json.NewDecoder(io.LimitReader(r.Body, apiRequestBodyLimit)).Decode(&request); err != nil {
		writeAPIError(w, http.StatusBadRequest, "invalid_json", "The ask is not valid JSON.")
		return
	}
	if request.Op != "answer" || strings.TrimSpace(request.SessionID) != "" {
		writeAPIError(w, http.StatusBadRequest, "invalid_request", "This socket takes only the person's answer to an ask.")
		return
	}
	r = localPersonRequest(r)
	d.answerAskLocally(r.Context(), w, request, principalFromRequest(r))
}
