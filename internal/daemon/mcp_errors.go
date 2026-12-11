package daemon

import (
	"errors"
	"net/http"
	"slices"
	"strings"
)

func mcpRefusalFor(err error) *mcpRefusal {
	var refusal *mcpRefusal
	if errors.As(err, &refusal) {
		return refusal
	}
	var failure *actionError
	if !errors.As(err, &failure) {
		return &mcpRefusal{Code: "refused", Message: err.Error(), Retryable: true}
	}
	mapped, _ := mcpCodeFor(failure.Status, failure.Code)
	mapped.Message, mapped.actionCode = failure.Message, failure.Code
	if mapped.Detail == nil && len(failure.Extra) > 0 {
		mapped.Detail = map[string]any{}
	}
	for key, value := range failure.Extra {
		mapped.Detail[key] = value
	}
	return &mapped
}

var refusedConflicts = []string{"conflict", "nothing_to_stop", "daemon_session", "coordinator_exists", "no_lead", "fork_turn_unknown", "not_replaced", "project_history", "project_linked", "project_not_linked", "account_unroutable", "account_disabled", "prefix_would_hide_account"}

func mcpCodeFor(status int, code string) (mcpRefusal, bool) {
	switch {
	case code == "ledger_owner_unreachable":
		return mcpRefusal{Code: "owner_unreachable", Retryable: true}, true
	case code == ledgerOwnerOutdatedCode:
		return mcpRefusal{Code: "owner_outdated", Retryable: true}, true
	case status == http.StatusBadRequest:
		return mcpRefusal{Code: "invalid"}, true
	case status == http.StatusForbidden:
		return mcpRefusal{Code: "refused"}, true
	case status == http.StatusNotFound:
		return mcpRefusal{Code: "not_found"}, true
	case status == http.StatusConflict && code == movedCode:
		return mcpRefusal{Code: "moved", Retryable: true}, true
	case status == http.StatusConflict && code == startItemHeldCode:
		return mcpRefusal{Code: startItemHeldCode}, true
	case status == http.StatusConflict && code == "stale":
		return mcpRefusal{Code: "not_found", Detail: map[string]any{"stale": true}}, true
	case status == http.StatusConflict && (code == "move_busy" || code == "switch_busy" || code == "session_adopt_busy"):
		return mcpRefusal{Code: "busy", Retryable: true}, true
	case status == http.StatusConflict && (slices.Contains(refusedConflicts, code) || strings.HasSuffix(code, "_refused") || strings.HasSuffix(code, "_needs_consent")):
		return mcpRefusal{Code: "refused"}, true
	case status == http.StatusBadGateway && code == "control_failed":
		return mcpRefusal{Code: "busy", Retryable: true}, true
	case status == http.StatusBadGateway && strings.HasSuffix(code, "_unknown"), status == http.StatusConflict && code == "action_outcome_unknown":
		return mcpRefusal{Code: "busy", Detail: map[string]any{"outcome": "unknown"}}, true
	case status == http.StatusBadGateway && (code == "bad_gateway" || code == "account_not_switched" || code == "prefix_not_served" || strings.HasSuffix(code, "_failed")):
		return mcpRefusal{Code: "refused", Retryable: true}, true
	case status == http.StatusInternalServerError, status == http.StatusServiceUnavailable && code == worktreeFailedCode:
		return mcpRefusal{Code: "refused", Retryable: true}, true
	}
	return mcpRefusal{Code: "refused"}, false
}
