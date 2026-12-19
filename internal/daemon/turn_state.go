package daemon

import (
	"fmt"
	"regexp"
	"slices"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/coordinator"
	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/projectresolve"
	"github.com/zm2231/agenthail/internal/registry"
)

const (
	turnDone          = "done"
	turnWaitingPerson = "waiting_person"
	turnWaitingWork   = "waiting_work"
	turnContinuing    = "continuing"
	// turnUnjudged is a turn whose judgment failed: it may still need the person, so it never reads done.
	turnUnjudged = "unjudged"

	turnSourceFacts   = "facts"
	turnSourceJudge   = "judge"
	turnSourceEndTurn = "endTurn"
	// turnSourceEvent is a turn that ended waiting on an event through end_turn's until: it waits on no one.
	turnSourceEvent = "event"
	turnSourceSleep = "sleep"
)

type dashboardTurnState struct {
	State  string `json:"state"`
	Reason string `json:"reason,omitempty"`
	Source string `json:"source"`
	// TurnID and Pushed name a judged needs-you turn and whether its host pushed it to the person's devices, so a viewer pushes the same turn once under the host's key.
	TurnID   string `json:"turnId,omitempty"`
	Pushed   bool   `json:"pushed,omitempty"`
	Headline string `json:"headline,omitempty"`
	// OnLead marks a worker waiting on its hearer; Escalated, a wait that moved from the hearer to the person because the hearer passed it on or could not act.
	OnLead    bool `json:"onLead,omitempty"`
	Escalated bool `json:"escalated,omitempty"`
	// Parked marks a wait on a hearer carried on unchanged from an earlier turn: its hearer was told of it then, so it is
	// not told again and does not hold the wait in Needs you.
	Parked bool `json:"parked,omitempty"`
	// Until is when a sleeping turn wakes; each viewer shows it in its own zone.
	Until time.Time `json:"until,omitzero"`
}

type leadRef struct {
	sessionID, name, role string
}

type leadDirectory struct {
	byProject    map[string]leadRef
	aliases      map[string]string
	starters     map[string]string
	coordinating map[string]bool
}

func (d *Daemon) loadLeadDirectory() (leadDirectory, error) {
	specs, err := d.Registry.Coordinators()
	if err != nil {
		return leadDirectory{}, err
	}
	aliases, err := d.Registry.ListAliases()
	if err != nil {
		return leadDirectory{}, err
	}
	starters, err := d.Registry.SessionStarters()
	if err != nil {
		return leadDirectory{}, err
	}
	coordinating, err := d.Registry.CoordinatingSessions()
	if err != nil {
		return leadDirectory{}, err
	}
	directory := leadDirectory{byProject: make(map[string]leadRef, len(specs)), aliases: make(map[string]string, len(aliases)), starters: starters, coordinating: coordinating}
	service := d.coordinator()
	for _, spec := range specs {
		if lead, ok := service.HearingLead(spec.ProjectID); ok {
			if id := service.LeadSession(lead); id != "" {
				directory.byProject[spec.ProjectID] = leadRef{sessionID: id, name: lead.Name}
			}
		}
	}
	for _, alias := range aliases {
		directory.aliases[alias.SessionID] = alias.Name
	}
	return directory, nil
}

// hearersOf are the sessions that hear the session's waits before the person, in order, as its asks and prompts.
func (l leadDirectory) hearersOf(sessionID string, project *projectresolve.CatalogProject) []leadRef {
	lead, _ := l.leadOf(project)
	var refs []leadRef
	for _, hearer := range coordinator.HearersOf(sessionID, l.starters[sessionID], lead.sessionID, l.coordinating[sessionID]) {
		name := l.aliases[hearer.ID]
		if name == "" && lead.sessionID == hearer.ID {
			name = lead.name
		}
		refs = append(refs, leadRef{sessionID: hearer.ID, name: name, role: hearer.Role})
	}
	return refs
}

// firstHearerOf is the hearer a session answers to, whether or not it can hear now: a row names it, so it reads the same
// while a hearer comes and goes, and a wait it holds moves to the person when no hearer can act.
func (l leadDirectory) firstHearerOf(sessionID string, project *projectresolve.CatalogProject) (leadRef, bool) {
	if hearers := l.hearersOf(sessionID, project); len(hearers) > 0 {
		return hearers[0], true
	}
	return leadRef{}, false
}

// actingHearerOf is the first hearer that can act now, by acts; a wait passes over one that cannot.
func (l leadDirectory) actingHearerOf(sessionID string, project *projectresolve.CatalogProject, acts func(sessionID string) bool) (leadRef, bool) {
	return firstActing(l.hearersOf(sessionID, project), acts)
}

func firstActing(refs []leadRef, acts func(sessionID string) bool) (leadRef, bool) {
	for _, ref := range refs {
		if acts(ref.sessionID) {
			return ref, true
		}
	}
	return leadRef{}, false
}

// waitTargets are the sessions a wait on a session rather than the person goes to, in order: the session it names, then
// its hearers. A wait on its lead names no session and goes to its hearers.
func (l leadDirectory) waitTargets(sessionID string, project *projectresolve.CatalogProject, waitingFor string) []leadRef {
	hearers := l.hearersOf(sessionID, project)
	if waitingFor == registry.WaitForLead {
		return hearers
	}
	targets := []leadRef{{sessionID: waitingFor, name: l.aliases[waitingFor], role: waitTargetNamed}}
	for _, hearer := range hearers {
		if hearer.sessionID != waitingFor {
			targets = append(targets, hearer)
		}
	}
	return targets
}

const waitTargetNamed = "named"

func (r leadRef) label() string {
	switch {
	case r.name != "":
		return "@" + r.name
	case r.role == waitTargetNamed:
		return "the session it waits on"
	}
	return "the session that started it"
}

func (l leadDirectory) leadOf(project *projectresolve.CatalogProject) (leadRef, bool) {
	if project == nil {
		return leadRef{}, false
	}
	if lead, ok := l.byProject[project.ID]; ok {
		return lead, true
	}
	lead, ok := l.byProject[project.LocalID]
	return lead, ok
}

func (l leadDirectory) named(sessionID string) string {
	if alias := l.aliases[sessionID]; alias != "" {
		return "@" + alias
	}
	return "a session"
}

// A wait on the person named through end_turn comes before the facts recorded when the turn ended, which come before the judge, and a worker with a hearer waits on it rather than the person, since that is who it talks to.
// A turn that called end_turn, so its judgment keeps a headline, said whether it waits through waitingOn: the judge never
// makes it wait on anyone, and its agent is told instead (tellUnaskedQuestion).
func turnStateOf(row *dashboardSession, judgment *registry.TurnJudgment, leads leadDirectory) *dashboardTurnState {
	if row.Ask.asksPerson() {
		return &dashboardTurnState{State: turnWaitingPerson, Source: turnSourceFacts}
	}
	if end := row.EndTurn; end != nil && !end.SleepsUntil.IsZero() {
		return &dashboardTurnState{State: turnWaitingWork, Reason: end.Headline, Source: turnSourceSleep, TurnID: end.TurnID, Until: end.SleepsUntil}
	}
	if end := row.EndTurn; end != nil && end.Until != "" {
		return &dashboardTurnState{State: turnWaitingWork, Reason: end.Until, Source: turnSourceEvent, TurnID: end.TurnID}
	}
	if judgment != nil && judgment.TurnID != "" && row.EndTurn.waits() && judgment.TurnID != row.EndTurn.TurnID {
		judgment = nil
	}
	hearer, hasHearer := leadRef{}, false
	if row.EndTurn.waits() || judgment != nil {
		hearer, hasHearer = leads.firstHearerOf(row.ID, row.Project)
	}
	if end := row.EndTurn; end.waits() && (end.Escalated || end.WaitingFor == "" && !hasHearer) {
		return end.personWait(hasHearer)
	}
	if judgment != nil {
		facts := judgment.Facts
		var awaited []string
		for _, target := range append(slices.Clone(facts.AskedOf), facts.Awaiting...) {
			if target != registry.AskToPerson && !slices.Contains(awaited, target) {
				awaited = append(awaited, target)
			}
		}
		switch {
		case hasHearer && slices.Contains(awaited, hearer.sessionID):
			if state := hearerWait(hearer, judgment, turnSourceFacts); state != nil {
				return state
			}
		case len(awaited) > 0:
			return &dashboardTurnState{State: turnWaitingWork, Reason: namedSessions(awaited, leads), Source: turnSourceFacts}
		case len(facts.Children) > 0:
			return &dashboardTurnState{State: turnWaitingWork, Reason: namedSessions(facts.Children, leads), Source: turnSourceFacts}
		case facts.BackgroundRunning:
			return &dashboardTurnState{State: turnWaitingWork, Reason: "background work", Source: turnSourceFacts}
		}
	}
	if end := row.EndTurn; end.waits() {
		if end.WaitingFor != "" && !end.Escalated {
			if targets := leads.waitTargets(row.ID, row.Project, end.WaitingFor); len(targets) > 0 {
				return &dashboardTurnState{State: turnWaitingWork, Reason: targets[0].label(), Source: turnSourceEndTurn, TurnID: end.TurnID, OnLead: true, Parked: end.repeated()}
			}
		}
		if hasHearer && !end.Escalated {
			return &dashboardTurnState{State: turnWaitingWork, Reason: hearer.label(), Source: turnSourceEndTurn, TurnID: end.TurnID, OnLead: true, Parked: end.repeated()}
		}
		return end.personWait(hasHearer)
	}
	if judgment != nil && judgment.Error != "" {
		return &dashboardTurnState{State: turnUnjudged, Source: turnSourceJudge}
	}
	if judgment != nil {
		switch judgment.State {
		case turnWaitingPerson:
			if judgment.Headline != "" {
				break
			}
			if hasHearer || !judgment.LeadEscalated.IsZero() {
				if state := hearerWait(hearer, judgment, turnSourceJudge); state != nil {
					return state
				}
				break
			}
			words := judgedWords(judgment)
			if words == "" {
				break
			}
			return &dashboardTurnState{State: turnWaitingPerson, Reason: words, Source: turnSourceJudge, TurnID: judgment.TurnID, Pushed: !judgment.PushedAt.IsZero(), Headline: shownLine(words, headlineShownRunes)}
		case turnDone, turnWaitingWork, turnContinuing:
			return &dashboardTurnState{State: judgment.State, Source: turnSourceJudge}
		}
	}
	if row.EndTurn != nil {
		return &dashboardTurnState{State: turnDone, Source: turnSourceEndTurn}
	}
	return nil
}

// A worker's judged wait on its hearer names no request the person could act on, so once it moves to them it says why and what the turn said.
// A judged wait that cannot say what it waits on is no wait: nil, since no one is given anything to act on.
func hearerWait(hearer leadRef, judgment *registry.TurnJudgment, source string) *dashboardTurnState {
	words := judgedWords(judgment)
	if judgment.LeadEscalated.IsZero() {
		if source == turnSourceJudge && words == "" {
			return nil
		}
		return &dashboardTurnState{State: turnWaitingWork, Reason: hearer.label(), Source: source, TurnID: judgment.TurnID, OnLead: true}
	}
	reason := judgment.EscalationNote
	if reason == "" {
		reason = words
	} else if words != "" {
		reason += ": " + words
	}
	if reason == "" {
		return nil
	}
	return &dashboardTurnState{State: turnWaitingPerson, Reason: reason, Source: source, TurnID: judgment.TurnID, Pushed: !judgment.PushedAt.IsZero(), Headline: shownLine(reason, headlineShownRunes), Escalated: true}
}

// A judged turn says what it waits on in its end_turn headline; a turn that never called end_turn, as in a terminal session, says it in the last sentences of its reply, held to the length end_turn allows a wait.
func judgedWords(judgment *registry.TurnJudgment) string {
	if judgment.Headline != "" {
		return judgment.Headline
	}
	return shownLine(plainWords(judgment.Ending), waitingOnRunes)
}

var (
	markdownStrong = regexp.MustCompile(`\*\*([^*]+)\*\*`)
	// Underscores inside a word are part of a name, not emphasis.
	markdownUnderscored = regexp.MustCompile(`\b__([^_]+)__\b`)
	markdownCode        = regexp.MustCompile("`([^`]+)`")
	// A dash before a number may be its sign, so it stays.
	markdownLead = regexp.MustCompile(`^(?:#{1,6}\s+|\*\s+|\d+[.)]\s+|[-+]\s+(\D))`)
)

func plainWords(text string) string {
	text = markdownUnderscored.ReplaceAllString(markdownStrong.ReplaceAllString(text, "$1"), "$1")
	text = markdownCode.ReplaceAllString(text, "$1")
	return strings.TrimSpace(markdownLead.ReplaceAllString(strings.TrimSpace(text), "$1"))
}

func namedSessions(ids []string, leads leadDirectory) string {
	if len(ids) == 1 {
		return leads.named(ids[0])
	}
	return fmt.Sprintf("%s and %s", leads.named(ids[0]), daemonapi.CountText(len(ids)-1, "other"))
}

func (end *dashboardEndTurn) personWait(hasHearer bool) *dashboardTurnState {
	reason := end.WaitingOn
	if end.EscalationNote != "" {
		reason += " (" + end.EscalationNote + ")"
	}
	return &dashboardTurnState{State: turnWaitingPerson, Reason: reason, Source: turnSourceEndTurn, TurnID: end.TurnID, Pushed: end.WaitPushed, Headline: shownLine(reason, headlineShownRunes), Escalated: end.Escalated && hasHearer}
}

func turnStateLabel(state *dashboardTurnState, now time.Time) string {
	switch state.State {
	case turnDone:
		return "Done"
	case turnWaitingPerson:
		return "Needs you"
	case turnContinuing:
		return "Said it would continue"
	case turnUnjudged:
		return "Ended, not checked"
	case turnWaitingWork:
		switch state.Source {
		case turnSourceSleep:
			return sleepingLabel(state, now, time.Local)
		case turnSourceEvent:
			return "Waiting for " + state.Reason
		}
		if state.Parked {
			return "Parked on " + state.Reason
		}
		if state.Reason != "" {
			return "Waiting on " + state.Reason
		}
		return "Waiting"
	}
	return ""
}

func sleepingLabel(state *dashboardTurnState, now time.Time, zone *time.Location) string {
	until, today := state.Until.In(zone), now.In(zone)
	format := "15:04 MST"
	if until.YearDay() != today.YearDay() || until.Year() != today.Year() {
		format = "Mon 15:04 MST"
	}
	label := "Sleeping until " + until.Format(format)
	if state.Reason != "" {
		label += " · " + state.Reason
	}
	return label
}
