package daemon

import (
	"context"
	"fmt"
	"net/http"
	"strings"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func (d *Daemon) doRelayAdd(ctx context.Context, _ principal, request dashboardActionRequest) (actionResult, error) {
	if request.FromID == "" || request.ToID == "" {
		return actionResult{}, actionFailed(http.StatusBadRequest, "invalid_request", "fromId and toId are required")
	}
	ctx, cancel := context.WithTimeout(ctx, surfaceOperationTimeout)
	defer cancel()
	fromID, fromErr := d.Registry.ResolveTarget(request.FromID)
	if fromErr != nil {
		return actionResult{}, actionFailed(http.StatusBadRequest, "invalid_request", fmt.Sprintf("resolve source agent: %s", fromErr))
	}
	toID, err := d.relayDestination(ctx, request.ToID)
	if err != nil {
		return actionResult{}, err
	}
	pattern := request.Pattern
	if pattern == "" {
		pattern = ".*"
	}
	fromSession, fromAdapter, err := d.relaySource(fromID)
	if err != nil {
		return actionResult{}, err
	}
	if err := d.Registry.PrepareRelaySource(ctx, fromAdapter, fromSession, request.Handoff); err != nil {
		return actionResult{}, actionFailed(http.StatusBadRequest, "invalid_request", err.Error())
	}
	id, err := d.Registry.AddRelayRoute(fromID, toID, pattern, request.Once != nil && *request.Once, request.Handoff)
	if err != nil {
		return actionResult{}, actionFailed(http.StatusBadRequest, "invalid_request", err.Error())
	}
	return actionOK(map[string]any{"ok": true, "id": id}), nil
}

func (d *Daemon) relayDestination(ctx context.Context, ref string) (string, error) {
	toID, err := d.resolveLinkTarget(ref)
	if err != nil {
		return "", actionFailed(http.StatusBadRequest, "invalid_request", fmt.Sprintf("resolve destination agent: %s", err))
	}
	toSession, err := d.Registry.Session(toID)
	if err != nil {
		return "", actionFailed(http.StatusNotFound, "not_found", "destination session not found")
	}
	if !d.hostOwned(toSession.ID) {
		adapter, err := d.adapters().For(toSession)
		if err != nil {
			return "", actionFailed(http.StatusConflict, "conflict", "destination surface is not configured")
		}
		if err := d.ensureDashboardWritable(ctx, adapter, toSession); err != nil {
			return "", actionFailed(http.StatusConflict, "conflict", err.Error())
		}
	}
	return toID, nil
}

func (d *Daemon) relaySource(id string) (*surface.Session, surface.Surface, error) {
	session, err := d.Registry.Session(id)
	if err != nil {
		return nil, nil, actionFailed(http.StatusNotFound, "not_found", "source session not found")
	}
	adapter, err := d.adapters().For(session)
	if err != nil {
		return nil, nil, actionFailed(http.StatusConflict, "conflict", "source surface is not configured")
	}
	return session, adapter, nil
}

func (d *Daemon) relayRoute(id int64) (registry.RouteRow, error) {
	route, err := d.Registry.RelayRoute(id)
	if err != nil {
		return registry.RouteRow{}, actionFailed(http.StatusNotFound, "not_found", err.Error())
	}
	return route, nil
}

func (d *Daemon) doRelayRemove(_ context.Context, _ principal, request dashboardActionRequest) (actionResult, error) {
	if err := d.Registry.RemoveRoute(request.RelayID); err != nil {
		return actionResult{}, actionFailed(http.StatusBadRequest, "invalid_request", err.Error())
	}
	return actionOK(map[string]any{"ok": true}), nil
}

func (d *Daemon) doRelayPause(_ context.Context, _ principal, request dashboardActionRequest) (actionResult, error) {
	if _, err := d.relayRoute(request.RelayID); err != nil {
		return actionResult{}, err
	}
	if err := d.Registry.PauseRelayRoute(request.RelayID); err != nil {
		return actionResult{}, actionFailed(http.StatusConflict, "conflict", err.Error())
	}
	return actionOK(map[string]any{"ok": true}), nil
}

// doRelayResume reads what the source said while paused before resuming, so
// the resumed relay skips it rather than sending it as new. A source it cannot
// read leaves the relay paused.
func (d *Daemon) doRelayResume(ctx context.Context, _ principal, request dashboardActionRequest) (actionResult, error) {
	route, err := d.relayRoute(request.RelayID)
	if err != nil {
		return actionResult{}, err
	}
	ctx, cancel := context.WithTimeout(ctx, surfaceOperationTimeout)
	defer cancel()
	goalKey := ""
	if route.Active && route.Paused {
		source, adapter, err := d.relaySource(route.FromSession)
		if err != nil {
			return actionResult{}, err
		}
		if err := d.captureRelays(ctx, nil, adapter, source); err != nil {
			return actionResult{}, actionFailed(http.StatusConflict, "conflict", fmt.Sprintf("relay #%d stays paused: cannot read what its source said while paused: %s", route.ID, err))
		}
		if route.Handoff == registry.HandoffGoalCompleted && surface.EffectiveCapabilities(adapter, source).Goal {
			goal, err := adapter.GoalGet(ctx, source)
			if err != nil {
				return actionResult{}, actionFailed(http.StatusConflict, "conflict", fmt.Sprintf("relay #%d stays paused: cannot read its source's goal: %s", route.ID, err))
			}
			if goal != nil && !goal.CreatedAt.IsZero() && (goal.Status == surface.GoalStatusComplete || goalStopped(goal.Status)) {
				goalKey = goalKeyOf(goal)
			}
		}
	}
	skipped, err := d.Registry.ResumeRelayRoute(route.ID, goalKey)
	if err != nil {
		return actionResult{}, actionFailed(http.StatusConflict, "conflict", err.Error())
	}
	return actionOK(map[string]any{"ok": true, "skipped": skipped}), nil
}

func (d *Daemon) doRelayEdit(ctx context.Context, _ principal, request dashboardActionRequest) (actionResult, error) {
	route, err := d.relayRoute(request.RelayID)
	if err != nil {
		return actionResult{}, err
	}
	ctx, cancel := context.WithTimeout(ctx, surfaceOperationTimeout)
	defer cancel()
	var edit registry.RelayEdit
	if strings.TrimSpace(request.ToID) != "" {
		toID, err := d.relayDestination(ctx, request.ToID)
		if err != nil {
			return actionResult{}, err
		}
		edit.ToSession = &toID
	}
	if request.Pattern != "" {
		edit.Pattern = &request.Pattern
	}
	edit.Once = request.Once
	if handoff := strings.TrimSpace(request.Handoff); handoff != "" {
		edit.Handoff = &handoff
		if handoff != route.Handoff {
			source, adapter, err := d.relaySource(route.FromSession)
			if err != nil {
				return actionResult{}, err
			}
			if err := d.Registry.PrepareRelaySource(ctx, adapter, source, handoff); err != nil {
				return actionResult{}, actionFailed(http.StatusBadRequest, "invalid_request", err.Error())
			}
		}
	}
	if err := d.Registry.EditRelayRoute(route.ID, edit); err != nil {
		return actionResult{}, actionFailed(http.StatusBadRequest, "invalid_request", err.Error())
	}
	return actionOK(map[string]any{"ok": true}), nil
}

func relayEditSummary(request dashboardActionRequest, session func(string) string) string {
	var changes []string
	if strings.TrimSpace(request.ToID) != "" {
		changes = append(changes, "to "+session(request.ToID))
	}
	if request.Pattern != "" {
		changes = append(changes, "pattern /"+request.Pattern+"/")
	}
	if request.Once != nil && *request.Once {
		changes = append(changes, "once")
	} else if request.Once != nil {
		changes = append(changes, "persistent")
	}
	if handoff := strings.TrimSpace(request.Handoff); handoff != "" {
		changes = append(changes, "when "+handoff)
	}
	if len(changes) == 0 {
		return ""
	}
	return ": " + strings.Join(changes, ", ")
}
