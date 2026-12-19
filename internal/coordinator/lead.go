package coordinator

import (
	"fmt"
	"strings"

	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

// ProjectLead returns the one coordinator of a project, on any paired host.
// Coordinators of one project on two hosts are a conflict to resolve, never
// a pick. where names the project in the refusals.
func (s Service) ProjectLead(projectID, where string) (registry.CoordinatorSpec, error) {
	specs, err := s.Registry.ProjectCoordinators(projectID)
	if err != nil {
		return registry.CoordinatorSpec{}, err
	}
	switch len(specs) {
	case 0:
		return registry.CoordinatorSpec{}, fmt.Errorf("%s has no coordinator; use 'agenthail coordinator new' or 'agenthail coordinator set'", where)
	case 1:
		return specs[0], nil
	}
	return registry.CoordinatorSpec{}, fmt.Errorf("%s has coordinators %s; resolve it with 'agenthail coordinator set --replace' on one host", where, s.Refs(specs))
}

// Who hears a session's prompts, asks and waits before the person: its
// starter while that can hear, else its project's lead. A lead has no hearer.
func (s Service) PromptHearer(sessionID, projectID, where string) (string, string, bool) {
	for _, hearer := range s.Hearers(sessionID, projectID, where) {
		if !s.Archived(hearer.ID) {
			return hearer.ID, hearer.Role, true
		}
	}
	return "", "", false
}

// Hearers are the sessions that hear a session before the person, in order, whether or not they can hear now.
func (s Service) Hearers(sessionID, projectID, where string) []Hearer {
	_, coordinates := s.Of(sessionID)
	lead := ""
	if spec, ok := s.HearingLead(projectID); ok && projectID != "" {
		lead = s.LeadSession(spec)
	}
	return HearersOf(sessionID, s.starterOf(sessionID), lead, coordinates)
}

// HearersOf is the rule over what is known of a session: the session that started it, when a notice can reach that
// one, then its project's lead. A lead, or a session that coordinates a project, has none.
func HearersOf(sessionID, starter, lead string, coordinates bool) []Hearer {
	if coordinates || lead == sessionID {
		return nil
	}
	var hearers []Hearer
	if starter != "" && starter != sessionID && !surface.IsUnrepliableSender(starter) {
		hearers = append(hearers, Hearer{starter, "spawner"})
	}
	if lead != "" && lead != starter {
		hearers = append(hearers, Hearer{lead, "lead"})
	}
	return hearers
}

// HearingLead is the coordinator that hears a project's sessions here: its one coordinator, or this host's own
// when each host names one.
func (s Service) HearingLead(projectID string) (registry.CoordinatorSpec, bool) {
	specs, err := s.Registry.ProjectCoordinators(projectID)
	if err != nil || len(specs) == 0 {
		return registry.CoordinatorSpec{}, false
	}
	if len(specs) == 1 {
		return specs[0], true
	}
	var own []registry.CoordinatorSpec
	for _, spec := range specs {
		if s.ownHost(spec) {
			own = append(own, spec)
		}
	}
	if len(own) != 1 {
		return registry.CoordinatorSpec{}, false
	}
	return own[0], true
}

func (s Service) ownHost(spec registry.CoordinatorSpec) bool {
	identity, err := s.Registry.HostIdentity()
	return spec.HostID == "" || err == nil && spec.HostID == identity.ID
}

type Hearer struct{ ID, Role string }

// Archived reports a session archived where it runs, so it no longer hears anyone. A session that only ended still
// hears: a message resumes it. One not seen yet is not archived, so a notice to it is tried.
func (s Service) Archived(sessionID string) bool {
	if _, id, qualified := hosts.Split(sessionID); qualified {
		sessionID = id
	}
	archived, err := s.Registry.SessionArchivedWhereItRuns(sessionID)
	return err == nil && archived
}

// Oversees reports whether sourceID may steer sessionID mid-turn: it is the
// session's lead or the session that started it.
func (s Service) Oversees(sourceID, sessionID, projectID, where string) bool {
	if sourceID == "" || sourceID == sessionID {
		return false
	}
	return sourceID == s.starterOf(sessionID) || sourceID == s.leadOf(sessionID, projectID, where)
}

func (s Service) leadOf(sessionID, projectID, where string) string {
	if _, coordinates := s.Of(sessionID); coordinates || projectID == "" {
		return ""
	}
	spec, ok := s.HearingLead(projectID)
	if !ok {
		return ""
	}
	if lead := s.LeadSession(spec); lead != sessionID {
		return lead
	}
	return ""
}

func (s Service) starterOf(sessionID string) string {
	origin, found, err := s.Registry.SessionOrigin(sessionID)
	if err != nil || !found || origin.CreatorID == sessionID {
		return ""
	}
	return origin.CreatorID
}

func (s Service) LeadSession(spec registry.CoordinatorSpec) string {
	if spec.HostID == "" {
		id, err := s.Registry.CoordinatorSessionID(spec)
		if err != nil {
			return ""
		}
		return id
	}
	id := spec.SessionID
	if host, target, ok := hosts.Split(id); ok {
		if host != spec.HostID {
			return ""
		}
		id = target
	}
	if owner, err := s.Registry.SessionHost(id); err != nil || id == "" || owner != spec.HostID {
		return ""
	}
	return id
}

// Ref is how a person names a coordinator: @name on this host, host::@name
// on a paired host.
func (s Service) Ref(spec registry.CoordinatorSpec) string {
	if s.ownHost(spec) {
		return "@" + spec.Name
	}
	return s.HostName(spec.HostID) + hosts.Separator + "@" + spec.Name
}

func (s Service) Refs(specs []registry.CoordinatorSpec) string {
	refs := make([]string, 0, len(specs))
	for _, spec := range specs {
		refs = append(refs, s.Ref(spec))
	}
	return strings.Join(refs, " and ")
}

func (s Service) HostName(hostID string) string {
	if host, err := s.Registry.Host(hostID); err == nil && host.Name != "" {
		return host.Name
	}
	return hostID
}
