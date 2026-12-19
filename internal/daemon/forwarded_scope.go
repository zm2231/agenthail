package daemon

import (
	"fmt"
	"net/http"
	"strings"

	"github.com/zm2231/agenthail/internal/agentroles"
	"github.com/zm2231/agenthail/internal/surface"
)

// forwardedScope checks an agent's action that a paired host sent here. The
// sending host admitted it from the owning host's answer; this host records
// the session's project, its starters, whether it is archived and its
// permission rank, so it decides again. It also knows whether the caller
// started or leads the session and whether the session is in another
// project, so it picks which of the caller's decisions applies and returns
// it.
func (d *Daemon) forwardedScope(session surface.Session, request dashboardActionRequest) (string, error) {
	if !request.scoped() || surface.IsAgentIdentity(&session) {
		return "", nil
	}
	started, err := d.startedVia(request.SourceSessionID, session.ID)
	if err != nil {
		return "", err
	}
	cross, err := d.forwardedLimits(session, request, started)
	if err != nil || cross != "" {
		return cross, err
	}
	decision := request.ScopeControl
	if decision == "" {
		if request.ScopeCrossSend != "" || request.ScopeCrossSteer != "" {
			return agentroles.Allow, nil
		}
		return "", nil
	}
	if started || d.oversees(request.SourceSessionID, session) {
		decision = request.ScopeOverseen
	}
	if decision == agentroles.Ask {
		return "", scopeFailure("not_queued", fmt.Sprintf("the caller's role leaves this action on %s to the person", session.ID))
	}
	return decision, nil
}

// forwardedLimits returns the caller's cross-project decision when the
// session is in another project and the caller did not start it; only a
// message, or a steer or interrupt, reaches such a session, as on the host
// the caller runs on.
func (d *Daemon) forwardedLimits(session surface.Session, request dashboardActionRequest, started bool) (string, error) {
	cross := ""
	if project := d.resolveProject(session); !started && (request.ScopeProjectID == "" || project != request.ScopeProjectID) {
		if cross = forwardedCross(request); cross == "" {
			return "", scopeFailure("different_project", fmt.Sprintf("%s is not in the caller's project and the caller did not start it; the caller's role does not let it %s a session in another project on another host", session.ID, crossVerb(request.Action)))
		}
	}
	if request.Action != "session-unarchive" {
		archived, err := d.Registry.SessionArchived(session.ID)
		if err != nil {
			return "", err
		}
		if archived {
			return "", scopeFailure("archived", fmt.Sprintf("%s is archived", session.ID))
		}
	}
	if request.ScopeRank == "" {
		return cross, nil
	}
	raw, err := d.Registry.SessionCeiling(session.ID)
	if err != nil {
		return "", err
	}
	target, err := parseCeiling(raw)
	if err != nil {
		return "", err
	}
	if !target.within(sessionCeiling{Permission: request.ScopeRank}) {
		return "", scopeFailure("exceeds_ceiling", fmt.Sprintf("%s may do more than the caller may (%s), so the caller cannot control it", session.ID, request.ScopeRank))
	}
	if request.Action == "permission-mode" {
		rank, ok := claudePermissionRank[strings.TrimSpace(request.PermissionMode)]
		if !ok || !(sessionCeiling{Permission: rank}).within(sessionCeiling{Permission: target.Permission}) {
			return "", scopeFailure("exceeds_ceiling", fmt.Sprintf("%s is above %s's ceiling of %s", request.PermissionMode, session.ID, target.Permission))
		}
	}
	return cross, nil
}

func (r dashboardActionRequest) scoped() bool {
	return r.ScopeProjectID != "" || r.ScopeRank != "" || r.ScopeCrossSend != "" || r.ScopeCrossSteer != ""
}

func forwardedCross(request dashboardActionRequest) string {
	decision := ""
	switch request.Action {
	case "send":
		decision = request.ScopeCrossSend
	case "steer", "interrupt":
		decision = request.ScopeCrossSteer
	}
	if decision != agentroles.Allow && decision != agentroles.Notify {
		return ""
	}
	return decision
}

func crossVerb(action string) string {
	switch action {
	case "send":
		return "message"
	case "steer", "interrupt":
		return "steer or interrupt"
	}
	return "control"
}

func scopeFailure(rule, message string) error {
	return &actionError{Status: http.StatusForbidden, Code: "out_of_scope", Message: message, Extra: map[string]any{"detail": map[string]any{"rule": rule}}}
}
