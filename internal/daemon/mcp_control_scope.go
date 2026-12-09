package daemon

import (
	"context"
	"slices"
	"strings"

	"github.com/zm2231/agenthail/internal/agentroles"
	"github.com/zm2231/agenthail/internal/hosts"

	"github.com/zm2231/agenthail/internal/surface"
)

func (d *Daemon) mcpResolveSession(ref string) (*surface.Session, error) {
	ref = strings.TrimSpace(ref)
	if ref == "" {
		return nil, refuse("invalid", "target is required: a session id or @alias.")
	}
	id := ref
	if alias, err := d.Registry.LookupAlias(strings.TrimPrefix(ref, "@")); err == nil {
		id = alias
	}
	session, err := d.Registry.Session(id)
	if err != nil {
		return nil, refuse("not_found", "No session "+ref+".")
	}
	return session, nil
}

// controlReach is what the caller does to the target; a message, sent now
// or queued, alone may go up to the caller's spawner chain and to any session
// in its project. reachUnarchive is session control that, alone, may reach an
// archived session on a paired host, since it is how that archive is undone.
type controlReach int

const (
	reachMessage controlReach = iota
	reachSteer
	reachSession
	reachUnarchive
)

func (d *Daemon) mcpControlTarget(ctx context.Context, caller *mcpCaller, ref string) (*surface.Session, agentAction, error) {
	return d.mcpReachTarget(ctx, caller, ref, reachSession)
}

// mcpReachTarget resolves a target the caller may message, steer or act on.
// A target the person's policy admits comes with what to tell the person
// once the action has run.
func (d *Daemon) mcpReachTarget(ctx context.Context, caller *mcpCaller, ref string, reach controlReach) (*surface.Session, agentAction, error) {
	session, err := d.reachTarget(ctx, caller, ref, reach)
	if _, refusedAcross := approvableControl(err); !refusedAcross || session == nil {
		if err != nil {
			return nil, agentAction{}, err
		}
		notice, err := d.overseenControl(caller, session, reach)
		if err != nil {
			return nil, agentAction{}, err
		}
		return session, notice, nil
	}
	notice, admitted, crossErr := d.crossProjectReach(caller, session, reach)
	if crossErr != nil {
		return nil, agentAction{}, crossErr
	}
	if !admitted {
		return nil, agentAction{}, err
	}
	return session, agentAction{done: notice}, nil
}

// A session on a paired host is decided by that host, which knows its starter.
func (d *Daemon) overseenControl(caller *mcpCaller, session *surface.Session, reach controlReach) (agentAction, error) {
	if reach == reachMessage || caller.role == nil {
		return agentAction{}, nil
	}
	if _, _, remote := hosts.Split(session.ID); remote || !d.oversees(caller.session.ID, *session) {
		return agentAction{}, nil
	}
	switch caller.role.Decision(overseenControl) {
	case agentroles.Ask:
		return agentAction{}, overseenRefusal(session.ID, d.resolveDisplay(session.ID), reach)
	case agentroles.Notify:
		if reach == reachSteer {
			return agentAction{done: "Steered or interrupted " + d.resolveDisplay(session.ID)}, nil
		}
		return actionWords("", d.resolveDisplay(session.ID)), nil
	}
	return agentAction{}, nil
}

func (d *Daemon) reachTarget(ctx context.Context, caller *mcpCaller, ref string, reach controlReach) (*surface.Session, error) {
	upward := reach == reachMessage
	if strings.TrimSpace(ref) == "" {
		return nil, refuse("invalid", "target is required: a session id or @alias.")
	}
	session, remote, err := d.mcpTargets(caller).Resolve(ctx, strings.TrimSpace(ref))
	if err != nil {
		return nil, mcpTargetRefusal(err)
	}
	if remote != nil {
		return d.mcpRemoteTarget(caller, ref, *remote, reach)
	}
	if session.ID == caller.session.ID {
		return nil, refuse("invalid", "That is your own session.")
	}
	if surface.IsAgentIdentity(session) && upward {
		return session, nil
	}
	if host, err := d.Registry.SessionHost(session.ID); err != nil || host != "" {
		return nil, scopeRefusal(session.ID, "other_host", "That session runs on another host; reach a project's coordinator there by sending with project instead.")
	}
	ancestors, err := d.Registry.SessionAncestors(caller.session.ID)
	if err != nil {
		return nil, err
	}
	if slices.Contains(ancestors, session.ID) {
		if upward {
			return session, nil
		}
		return nil, scopeRefusal(session.ID, "down_only", mcpDownOnly)
	}
	if caller.has("control.all") {
		return session, nil
	}
	if caller.has("control.descendants") {
		descendants, err := d.Registry.SessionDescendants(caller.session.ID)
		if err != nil {
			return nil, err
		}
		if slices.Contains(descendants, session.ID) {
			if reach != reachUnarchive {
				if archived, err := d.Registry.SessionArchived(session.ID); err != nil || archived {
					if err == nil {
						err = scopeRefusal(session.ID, "archived", "That session is archived; restore it first.")
					}
					return nil, err
				}
			}
			return session, d.mcpCeilingCovers(caller, session.ID)
		}
	}
	if caller.has("control.project") && d.sameProject(caller, *session) {
		return session, d.mcpCeilingCovers(caller, session.ID)
	}
	if d.mcpIsProjectLead(caller, session.ID) {
		if upward {
			return session, nil
		}
		return nil, scopeRefusal(session.ID, "down_only", mcpDownOnly)
	}
	if d.sameProject(caller, *session) {
		if !upward {
			return nil, scopeRefusal(session.ID, "not_spawned_or_led", "That session is in your project but is not one you spawned or, as its project's coordinator, lead; you may send it a message, nothing more.")
		}
		archived, err := d.Registry.SessionArchived(session.ID)
		if err != nil {
			return nil, err
		}
		if archived {
			return nil, scopeRefusal(session.ID, "archived", "That session is archived.")
		}
		return session, nil
	}
	return session, crossProject(scopeRefusal(session.ID, "not_spawned_or_led", "That session is not in your project; reach another project through its coordinator, by sending with project."))
}

func (d *Daemon) crossProjectReach(caller *mcpCaller, session *surface.Session, reach controlReach) (string, bool, error) {
	action, what := crossProjectMessage, "Sent a message to "
	switch {
	case caller.extension != "" || reach == reachSession || reach == reachUnarchive:
		return "", false, nil
	case reach == reachSteer:
		if surface.IsAgentIdentity(session) {
			return "", false, nil
		}
		action, what = crossProjectSteer, "Steered or interrupted "
	}
	decision := caller.role.Decision(action)
	if decision == agentroles.Ask {
		return "", false, nil
	}
	// The owning host checks a paired host's session's archive and ceiling
	// and reports the decision it applied, which the notice follows.
	if _, _, remote := hosts.Split(session.ID); remote {
		return "", true, nil
	}
	if reach == reachSteer {
		if err := d.mcpCeilingCovers(caller, session.ID); err != nil {
			return "", false, err
		}
	} else if archived, err := d.Registry.SessionArchived(session.ID); err != nil || archived {
		if err == nil {
			err = scopeRefusal(session.ID, "archived", "That session is archived.")
		}
		return "", false, err
	}
	if decision == agentroles.Notify {
		return what + d.resolveDisplay(session.ID) + " in another project", true, nil
	}
	return "", true, nil
}

const mcpDownOnly = "Control flows down only: you may message your spawner or your project's coordinator, but not steer, interrupt, answer or change its goal or settings."

func (d *Daemon) mcpIsProjectLead(caller *mcpCaller, sessionID string) bool {
	if caller.project == nil {
		return false
	}
	spec, err := d.Registry.Coordinator(caller.project.ID)
	if err != nil || spec.HostID != "" {
		return false
	}
	lead, err := d.Registry.CoordinatorSessionID(spec)
	return err == nil && lead == sessionID
}

func (d *Daemon) mcpCeilingCovers(caller *mcpCaller, targetID string) error {
	limit, err := parseCeiling(caller.ceiling)
	if err != nil {
		return err
	}
	raw, err := d.Registry.SessionCeiling(targetID)
	if err != nil {
		return err
	}
	target, err := parseCeiling(raw)
	if err != nil {
		return err
	}
	if !target.within(limit) {
		return (&mcpRefusal{Code: "exceeds_ceiling", Message: "That session may do more than you may, so you cannot control it.", Detail: map[string]any{"axis": "target", "limit": limit}}).about(targetID)
	}
	return nil
}
