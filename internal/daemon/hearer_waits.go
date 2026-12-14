package daemon

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"net/http"
	"slices"
	"strconv"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

const turnWaitRequestPrefix = "turn:"

// A worker's wait stays with its hearer, as its asks do: the hearer is told when the wait appears and reminded on a
// widening schedule while it stays unanswered (advanceTurnWait). The hearer's own state never moves it, since a hearer
// busy or itself waiting on the person still gets to it. The wait moves to the person when it goes unanswered for
// turnWaitPersonAfter, when the hearer passes it on with a reason, or when the hearer cannot be reached
// (unreachableHearer); a wait moved because its hearer could not be reached goes back to it once it can be.
func (d *Daemon) sweepLeadWaits(ctx context.Context, now time.Time) {
	if err := d.Registry.PruneTurnWaits(); err != nil {
		d.log.Printf("worker waits: drop the waits no turn carries: %s", err)
	}
	ends, err := d.Registry.CurrentTurnEnds()
	if err != nil {
		d.log.Printf("worker waits: read turn ends: %s", err)
		return
	}
	judgments, err := d.Registry.CurrentTurnJudgments()
	if err != nil {
		d.log.Printf("worker waits: read turn judgments: %s", err)
		return
	}
	runOn, err := d.Registry.WaitsRunOn()
	if err != nil {
		d.log.Printf("worker waits: read the waits of running workers: %s", err)
		return
	}
	standing := map[string]bool{}
	if !anyLeadWaitCandidate(ends, judgments) && !anyUnreachedWait(ends, judgments) && len(runOn) == 0 {
		d.withdrawLapsedTurnWaitNotices(standing)
		return
	}
	rows, _, err := d.decisionRows(ctx)
	if err != nil {
		d.log.Printf("worker waits: read sessions: %s", err)
		return
	}
	leads, err := d.loadLeadDirectory()
	if err != nil {
		d.log.Printf("worker waits: read the leads: %s", err)
		return
	}
	byID := make(map[string]dashboardSession, len(rows))
	for _, row := range rows {
		byID[row.ID] = row
	}
	window := d.askRemindAfter()
	for _, row := range rows {
		state := row.TurnState
		if _, _, remote := hosts.Split(row.ID); remote || row.Archived {
			continue
		}
		if end, ok := runOn[row.ID]; ok {
			d.standRunOnWait(row, end, leads, standing)
			continue
		}
		if state == nil || state.TurnID == "" {
			continue
		}
		if !state.OnLead {
			d.returnUnreachedWait(row, judgments, leads, window, now)
			continue
		}
		explicit := state.Source == turnSourceEndTurn
		judgment, judged := judgments[row.ID]
		wait := turnWait{sessionID: row.ID, turnID: state.TurnID, toldTurnID: state.TurnID, explicit: explicit, judgment: judgment}
		switch {
		case explicit && row.EndTurn != nil:
			wait.since, wait.what = row.EndTurn.EndedAt, row.EndTurn.WaitingOn
			if state.Parked {
				wait.toldTurnID, wait.since = row.EndTurn.WaitOrigin, row.EndTurn.WaitSince
			}
		case !explicit && judged && judgment.TurnID == state.TurnID:
			wait.since, wait.what = judgment.EndedAt, judgedWords(&judgment)
		default:
			continue
		}
		told := leads.hearersOf(row.ID, row.Project)
		named := explicit && row.EndTurn.WaitingFor != ""
		if named {
			told = leads.waitTargets(row.ID, row.Project, row.EndTurn.WaitingFor)
		}
		for _, hearer := range told {
			standing[turnWaitNoticeKey(wait.sessionID, wait.toldTurnID, hearer.sessionID)] = true
		}
		target, ok, why := d.reachableHearer(told, window, now)
		if !ok {
			d.escalateTurnWait(wait, why, told, now)
			continue
		}
		// A worker awaiting a hearer's reply already asked it, so the hearer is not told again.
		if state.Source == turnSourceFacts {
			continue
		}
		if !d.advanceTurnWait(wait, target, told, now) && !named {
			d.escalateTurnWait(wait, target.label()+" could not be told", told, now)
		}
	}
	d.withdrawLapsedTurnWaitNotices(standing)
}

// turnWaitGaps are the minutes from a wait's last notice, or the hearer's answer if later, to its next reminder: each
// reminder waits longer than the last, and the last gap repeats. A hearer's answer keeps the step it reached.
var turnWaitGaps = []time.Duration{5 * time.Minute, 15 * time.Minute, 30 * time.Minute, 60 * time.Minute}

// turnWaitPersonAfter is how long a wait may go with no word from its hearer, nor a snooze, before it reaches the person.
const turnWaitPersonAfter = 2 * time.Hour

func turnWaitGap(step int) time.Duration {
	return turnWaitGaps[min(step, len(turnWaitGaps)-1)]
}

// advanceTurnWait tells the hearer of a wait it has not been told of, records its answers, holds the wait while it is
// snoozed and reminds the hearer at once when the snooze ends, reminds it on the widening schedule, and moves a wait
// unanswered for turnWaitPersonAfter to the person. It reports false only when a notice could not be queued.
func (d *Daemon) advanceTurnWait(wait turnWait, hearer leadRef, told []leadRef, now time.Time) bool {
	state, err := d.Registry.OpenTurnWait(wait.sessionID, wait.toldTurnID, wait.since)
	if err != nil {
		d.log.Printf("worker waits: read the wait of %s: %s", d.resolveDisplay(wait.sessionID), err)
		return true
	}
	if at, answered := d.turnWaitAnswer(wait, told, state); answered {
		if err := d.Registry.MarkTurnWaitAnswered(wait.sessionID, wait.toldTurnID, at); err != nil {
			d.log.Printf("worker waits: record that %s was answered: %s", d.resolveDisplay(wait.sessionID), err)
			return true
		}
		d.withdrawTurnWaitNotices(wait, told)
		if state, err = d.Registry.OpenTurnWait(wait.sessionID, wait.toldTurnID, wait.since); err != nil {
			return true
		}
	}
	if state.Snoozed() {
		if !d.turnWaitSnoozeEnds(state, now) {
			return true
		}
		ended, err := d.Registry.EndTurnWaitSnooze(wait.sessionID, wait.toldTurnID, state.SnoozedAt, now)
		if err != nil || !ended {
			return true
		}
		state.ToldAt, state.QuietSince, state.Step = time.Time{}, now, 0
	}
	if state.ToldAt.IsZero() || state.ToldTo != hearer.sessionID {
		return d.tellTurnWait(wait, hearer, told, state, now, false)
	}
	if !now.Before(state.QuietSince.Add(turnWaitPersonAfter)) {
		d.escalateTurnWait(wait, fmt.Sprintf("%s has not answered in %s", hearer.label(), hoursText(int(turnWaitPersonAfter.Hours()))), told, now)
		return true
	}
	if now.Before(later(state.QuietSince, state.ToldAt).Add(turnWaitGap(state.Step))) {
		return true
	}
	return d.tellTurnWait(wait, hearer, told, state, now, true)
}

func later(a, b time.Time) time.Time {
	if a.After(b) {
		return a
	}
	return b
}

// tellTurnWait queues the one notice of the wait that stands, withdrawing any earlier one not yet delivered.
func (d *Daemon) tellTurnWait(wait turnWait, hearer leadRef, told []leadRef, state registry.TurnWait, now time.Time, scheduled bool) bool {
	key, numbered := d.turnWaitNoticeKeyFor(wait, hearer, state)
	d.withdrawTurnWaitNotices(wait, told)
	if !d.tellTurnWaitHearer(wait, hearer, key, state.ToldTo == hearer.sessionID) {
		return false
	}
	if err := d.Registry.MarkTurnWaitTold(wait.sessionID, wait.toldTurnID, hearer.sessionID, now, numbered, scheduled); err != nil {
		d.log.Printf("worker waits: record the notice of %s: %s", d.resolveDisplay(wait.sessionID), err)
	}
	return true
}

// turnWaitNoticeKeyFor is the key of the wait's next notice to hearer: its first, or one numbered after it. A notice
// reads as a reminder only to a hearer already told of the wait since it last started over.
func (d *Daemon) turnWaitNoticeKeyFor(wait turnWait, hearer leadRef, state registry.TurnWait) (string, bool) {
	base := turnWaitNoticeKey(wait.sessionID, wait.toldTurnID, hearer.sessionID)
	if used, err := d.Registry.DeliveryKeyUsed(base); err == nil && !used {
		return base, false
	}
	return fmt.Sprintf("%s-again-%d", base, state.Reminders+1), true
}

// turnWaitAnswer is the newest message any of the wait's hearers sent the worker since the wait began, when it is newer
// than the last one recorded.
func (d *Daemon) turnWaitAnswer(wait turnWait, told []leadRef, state registry.TurnWait) (time.Time, bool) {
	var senders []string
	for _, hearer := range told {
		senders = append(senders, hearer.sessionID)
		if public := d.publicSessionID(hearer.sessionID); public != hearer.sessionID {
			senders = append(senders, public)
		}
	}
	at, found, err := d.Registry.LastMessagedAt(wait.sessionID, senders, wait.since)
	if err != nil {
		d.log.Printf("worker waits: read whether %s was answered: %s", d.resolveDisplay(wait.sessionID), err)
		return time.Time{}, false
	}
	return at, found && at.After(state.AnsweredAt)
}

func (d *Daemon) withdrawTurnWaitNotices(wait turnWait, told []leadRef) {
	for _, hearer := range told {
		base := turnWaitNoticeKey(wait.sessionID, wait.toldTurnID, hearer.sessionID)
		keys, err := d.Registry.PendingKeysWithPrefix(base)
		if err != nil {
			d.log.Printf("worker waits: read the notices of %s: %s", d.resolveDisplay(wait.sessionID), err)
			continue
		}
		for _, key := range keys {
			if !turnWaitKeyOf(key, base) {
				continue
			}
			if _, err := d.Registry.CancelPendingByKey(key); err != nil {
				d.log.Printf("worker waits: withdraw the notice %s: %s", key, err)
			}
		}
	}
}

// turnWaitKeyOf says whether key is one of the notices of the wait whose first notice is base.
func turnWaitKeyOf(key, base string) bool {
	return key == base || strings.HasPrefix(key, base+"-again-")
}

// standRunOnWait keeps the notices of a wait standing while its worker runs the turn after the one that ended with it,
// as a worker held to a goal does at once: that turn may carry the wait on. A wait whose hearers have answered the
// worker since the last answer recorded has its notices withdrawn.
func (d *Daemon) standRunOnWait(row dashboardSession, end registry.TurnEnd, leads leadDirectory, standing map[string]bool) {
	told := leads.hearersOf(row.ID, row.Project)
	if end.WaitingFor != "" {
		told = leads.waitTargets(row.ID, row.Project, end.WaitingFor)
	}
	wait := turnWait{sessionID: row.ID, toldTurnID: end.WaitOrigin, since: end.WaitSince}
	state, found, err := d.Registry.TurnWait(wait.sessionID, wait.toldTurnID)
	if err != nil {
		d.log.Printf("worker waits: read the wait of %s: %s", d.resolveDisplay(wait.sessionID), err)
	}
	if _, answered := d.turnWaitAnswer(wait, told, state); answered && found {
		return
	}
	for _, hearer := range told {
		standing[turnWaitNoticeKey(wait.sessionID, wait.toldTurnID, hearer.sessionID)] = true
	}
}

// returnUnreachedWait gives a wait moved to the person because no hearer could be reached back to its hearers once one
// can be; its next sweep tells that hearer as of a new wait. A wait a hearer passed on stays with the person.
func (d *Daemon) returnUnreachedWait(row dashboardSession, judgments map[string]registry.TurnJudgment, leads leadDirectory, window time.Duration, now time.Time) {
	state := row.TurnState
	explicit := state.Source == turnSourceEndTurn
	told := leads.hearersOf(row.ID, row.Project)
	note := ""
	switch {
	case explicit && row.EndTurn != nil && row.EndTurn.Escalated && row.EndTurn.TurnID == state.TurnID:
		note = row.EndTurn.EscalationNote
		if row.EndTurn.WaitingFor != "" {
			told = leads.waitTargets(row.ID, row.Project, row.EndTurn.WaitingFor)
		}
	case !explicit:
		judgment, judged := judgments[row.ID]
		if !judged || judgment.TurnID != state.TurnID || judgment.LeadEscalated.IsZero() {
			return
		}
		note = judgment.EscalationNote
	}
	if !unreachedNote(note) {
		return
	}
	if _, ok, _ := d.reachableHearer(told, window, now); !ok {
		return
	}
	var returned bool
	var err error
	if explicit {
		returned, err = d.Registry.ReturnTurnEnd(row.ID, state.TurnID, note)
	} else {
		returned, err = d.Registry.ReturnTurnJudgment(row.ID, state.TurnID, note)
	}
	if err != nil {
		d.log.Printf("worker waits: give the wait of %s turn %s back to its hearer: %s", d.resolveDisplay(row.ID), state.TurnID, err)
		return
	}
	if returned {
		origin := state.TurnID
		if explicit && row.EndTurn.repeated() {
			origin = row.EndTurn.WaitOrigin
		}
		if err := d.Registry.RestartTurnWait(row.ID, origin, now); err != nil {
			d.log.Printf("worker waits: start the returned wait of %s over: %s", d.resolveDisplay(row.ID), err)
		}
		d.requestCatalogDiscovery()
		d.publishEvent("state.changed", row.ID, map[string]string{"source": "lead-wait-returned"})
	}
}

func (d *Daemon) reachableHearer(hearers []leadRef, window time.Duration, now time.Time) (leadRef, bool, string) {
	why := ""
	target, ok := firstActing(hearers, func(id string) bool {
		reason := d.unreachableHearer(id, window, now)
		if why == "" {
			why = reason
		}
		return reason == ""
	})
	if !ok && len(hearers) > 0 && why != "" {
		why = hearers[0].label() + why
	}
	return target, ok, why
}

const (
	hearerArchived = " was archived or removed"
	hearerUnpaired = " is on a computer no longer paired"
	hearerSilent   = " is on a computer that has not answered since "
)

// unreachedNote reads a moved wait's note as its hearer's label and why it could not be reached. A hearer that passes a
// wait on writes its label, a colon and its reason, and no label holds a colon and a space.
func unreachedNote(note string) bool {
	if strings.Contains(note, ": ") {
		return false
	}
	return strings.HasSuffix(note, hearerArchived) || strings.HasSuffix(note, hearerUnpaired) || strings.Contains(note, hearerSilent)
}

// unreachableHearer says why a session cannot hear a worker's wait, ask or prompt, after its label, or "" when it can. Only
// these pass a hearer over: it was archived or removed, its computer is no longer paired, or its computer has not answered
// for the whole window. Whatever the hearer is doing, busy, ended, or itself waiting on the person, it gets to it: a
// message resumes an ended session.
func (d *Daemon) unreachableHearer(sessionID string, window time.Duration, now time.Time) string {
	hostID, id, qualified := hosts.Split(sessionID)
	if !qualified {
		id = sessionID
	} else if hostID == d.hostIdentity().ID {
		hostID, qualified = "", false
	}
	owner, err := d.Registry.SessionHost(id)
	if errors.Is(err, sql.ErrNoRows) && !qualified {
		return hearerArchived
	}
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return ""
	}
	if !qualified {
		hostID = owner
	}
	if hostID == "" {
		if d.coordinator().Archived(id) {
			return hearerArchived
		}
		return ""
	}
	host, err := d.Registry.Host(hostID)
	if errors.Is(err, registry.ErrHostNotFound) {
		return hearerUnpaired
	}
	if err != nil {
		return ""
	}
	if owner != hostID || d.coordinator().Archived(id) {
		return hearerArchived
	}
	last := host.LastContact()
	if host.State == hostStateConnected || last.IsZero() || now.Sub(last) < window {
		return ""
	}
	return hearerSilent + last.UTC().Format("15:04 UTC on Jan 2")
}

// A carried-on wait's hearer was told of it under the turn that first ended with it, toldTurnID; any other wait's is its own.
type turnWait struct {
	sessionID, turnID string
	toldTurnID        string
	explicit          bool
	judgment          registry.TurnJudgment
	since             time.Time
	what              string
}

func anyLeadWaitCandidate(ends map[string]registry.TurnEnd, judgments map[string]registry.TurnJudgment) bool {
	for _, end := range ends {
		if end.WaitingOn != "" && end.CompletedTurnID != "" && end.LeadEscalated.IsZero() {
			return true
		}
	}
	for _, judgment := range judgments {
		if judgment.LeadEscalated.IsZero() && (judgment.State == turnWaitingPerson && judgment.Headline == "" || len(judgment.Facts.AskedOf) > 0 || len(judgment.Facts.Awaiting) > 0) {
			return true
		}
	}
	return false
}

func anyUnreachedWait(ends map[string]registry.TurnEnd, judgments map[string]registry.TurnJudgment) bool {
	for _, end := range ends {
		if end.WaitingOn != "" && !end.LeadEscalated.IsZero() && unreachedNote(end.EscalationNote) {
			return true
		}
	}
	for _, judgment := range judgments {
		if !judgment.LeadEscalated.IsZero() && unreachedNote(judgment.EscalationNote) {
			return true
		}
	}
	return false
}

func (d *Daemon) withdrawLapsedTurnWaitNotices(standing map[string]bool) {
	keys, err := d.Registry.PendingKeysWithPrefix(turnWaitNoticePrefix)
	if err != nil {
		d.log.Printf("worker waits: read the queued notices: %s", err)
		return
	}
	for _, key := range keys {
		if turnWaitKeyStands(key, standing) {
			continue
		}
		if _, err := d.Registry.CancelPendingByKey(key); err != nil {
			d.log.Printf("worker waits: withdraw the notice %s: %s", key, err)
		}
	}
}

const turnWaitNoticePrefix = "turn-wait-"

// turnWaitNoticeKey is the key of the first notice to hearerID of the wait that began with turnID; each reminder adds a
// suffix to it.
func turnWaitNoticeKey(sessionID, turnID, hearerID string) string {
	return turnWaitNoticePrefix + sessionID + "-" + turnID + "-" + hearerID
}

func turnWaitKeyStands(key string, standing map[string]bool) bool {
	for base := range standing {
		if turnWaitKeyOf(key, base) {
			return true
		}
	}
	return false
}

// tellTurnWaitHearer queues the hearer's notice under key; it reports false only when it could not be queued.
func (d *Daemon) tellTurnWaitHearer(wait turnWait, hearer leadRef, key string, again bool) bool {
	target, mcp := d.askAddress(wait.sessionID, hearer.sessionID)
	message := turnWaitNotice(d.resolveDisplay(wait.sessionID), target, wait.turnID, wait.what, mcp, again)
	if _, err := d.sendNotice(noticeRecipient{sessionID: hearer.sessionID, role: "lead"}, message, key); err != nil {
		d.log.Printf("worker waits: tell %s that %s is waiting: %s", d.resolveDisplay(hearer.sessionID), d.resolveDisplay(wait.sessionID), err)
		return false
	}
	return true
}

func turnWaitNotice(name, target, turnID, what string, mcp, again bool) string {
	header := fmt.Sprintf("[agenthail] %s is waiting on you: %s", name, what)
	if again {
		header = fmt.Sprintf("[agenthail] Reminder: %s is still waiting on you: %s", name, what)
	}
	answer := fmt.Sprintf(`agenthail send %s "<your answer>"`, target)
	snooze := fmt.Sprintf(`agenthail answer %s snooze --request %s%s [--minutes N | --until condition:"<name>"]`, target, turnWaitRequestPrefix, turnID)
	pass := fmt.Sprintf(`agenthail answer %s escalate --request %s%s --reason "<why the person must decide>"`, target, turnWaitRequestPrefix, turnID)
	if mcp {
		answer = fmt.Sprintf(`agenthail_send {"target":%q,"message":"<your answer>"}`, target)
		snooze = fmt.Sprintf(`agenthail_answer {"requestId":%q,"sessionId":%q,"decision":"snooze","minutes":N}, or "until":{...} for an event`, turnWaitRequestPrefix+turnID, target)
		pass = fmt.Sprintf(`agenthail_answer {"requestId":%q,"sessionId":%q,"decision":"escalate","message":"<why the person must decide>"}`, turnWaitRequestPrefix+turnID, target)
	}
	return fmt.Sprintf("%s\nAnswer it: %s. Its next turn clears the wait.\nNot yet? Snooze it, with no minutes for \"I'll answer\" (60): %s\nOnly if the person must decide, pass it to them, saying why: %s", header, answer, snooze, pass)
}

func (d *Daemon) escalateTurnWait(wait turnWait, note string, told []leadRef, now time.Time) bool {
	var moved bool
	var err error
	if wait.explicit {
		moved, err = d.Registry.EscalateTurnEnd(wait.sessionID, wait.turnID, note, now)
	} else {
		moved, err = d.Registry.EscalateTurnJudgment(wait.sessionID, wait.turnID, note, now)
	}
	if err != nil {
		d.log.Printf("worker waits: move the wait of %s turn %s to the person: %s", d.resolveDisplay(wait.sessionID), wait.turnID, err)
		return false
	}
	if !moved {
		return false
	}
	d.withdrawTurnWaitNotices(wait, told)
	d.requestCatalogDiscovery()
	d.publishEvent("state.changed", wait.sessionID, map[string]string{"source": "lead-wait-escalated"})
	if wait.explicit {
		session, err := d.Registry.Session(wait.sessionID)
		if err != nil {
			d.log.Printf("worker waits: read %s: %s", d.resolveDisplay(wait.sessionID), err)
			return true
		}
		d.pushWaitingTurn(session, wait.turnID)
		return true
	}
	judgment := wait.judgment
	judgment.LeadEscalated, judgment.EscalationNote = now, note
	d.pushJudgedTurn(judgment)
	return true
}

const waitSnoozeChoice = "snooze"

// waitSnoozeRequest holds a wait's reminders for minutes, or until an event. With neither, the hearer says it will
// answer, and is reminded after waitSnoozeDefault.
type waitSnoozeRequest struct {
	Minutes int            `json:"minutes,omitempty"`
	Until   *mcpUntilInput `json:"until,omitempty"`
}

const (
	waitSnoozeDefault      = 60 * time.Minute
	waitSnoozeLeastMinutes = 5
	waitSnoozeMostMinutes  = 24 * 60
)

// answerTurnWait is a hearer acting on a worker's wait without answering it: snoozing its reminders, or passing it to
// the person with its reason. Only a hearer still running may.
func (d *Daemon) answerTurnWait(ctx context.Context, session *surface.Session, requestID string, request dashboardActionRequest, p principal) (actionResult, error) {
	choices := request.Decision.Choices
	snooze := slices.Equal(choices, []string{waitSnoozeChoice})
	if !snooze && !slices.Equal(choices, []string{askEscalate}) {
		return actionResult{}, invalidRequest("answer a wait by sending the session a message; snooze holds its reminders; escalate, with a reason, passes it to the person")
	}
	if !snooze && request.WaitSnooze != nil {
		return actionResult{}, invalidRequest("minutes and until go with decision snooze")
	}
	reason := oneLine(request.Decision.Message)
	if !snooze && reason == "" {
		return actionResult{}, invalidRequest("say in message why the person must decide")
	}
	wait, hearer, told, err := d.heardWait(session, strings.TrimPrefix(requestID, turnWaitRequestPrefix), p, request.SourceSessionID)
	if err != nil {
		return actionResult{}, err
	}
	if snooze {
		return d.snoozeTurnWait(ctx, session, requestID, wait, hearer, told, request.WaitSnooze)
	}
	if !d.escalateTurnWait(wait, hearer.label()+": "+reason, told, time.Now()) {
		return actionResult{}, staleRequest()
	}
	return actionOK(map[string]any{"ok": true, "result": map[string]any{"requestId": requestID, "outcome": "escalated", "routedTo": registry.AskToPerson}}), nil
}

// heardWait is the wait the worker's turn turnID stands on, and the hearer p that acts on it.
func (d *Daemon) heardWait(session *surface.Session, turnID string, p principal, source string) (turnWait, leadRef, []leadRef, error) {
	by := ""
	switch {
	case p.Kind == principalHost && source != "":
		by = source
	case p.Kind == principalSession && !p.ForPerson:
		by = p.Claimed
	default:
		return turnWait{}, leadRef{}, nil, invalidRequest("the person answers a wait in the session; only its hearer snoozes it or passes it on")
	}
	project, err := d.sessionProject(*session)
	if err != nil {
		return turnWait{}, leadRef{}, nil, actionFailed(http.StatusInternalServerError, "registry_error", err.Error())
	}
	leads, err := d.loadLeadDirectory()
	if err != nil {
		return turnWait{}, leadRef{}, nil, actionFailed(http.StatusInternalServerError, "registry_error", err.Error())
	}
	told := leads.hearersOf(session.ID, project)
	wait := turnWait{sessionID: session.ID, turnID: turnID, toldTurnID: turnID, explicit: true}
	end, found, err := d.Registry.CompletedTurnEnd(session.ID, turnID)
	if err != nil {
		return turnWait{}, leadRef{}, nil, actionFailed(http.StatusInternalServerError, "registry_error", err.Error())
	}
	if found && end.WaitingOn != "" && end.WaitingFor != "" {
		told = leads.waitTargets(session.ID, project, end.WaitingFor)
	}
	if found && end.WaitingOn != "" {
		wait.toldTurnID, wait.since, wait.what = end.WaitOrigin, end.WaitSince, end.WaitingOn
	}
	hearer, ok := firstActing(told, func(id string) bool { return id == by && !d.coordinator().Archived(id) })
	if !ok {
		return turnWait{}, leadRef{}, nil, actionFailed(http.StatusForbidden, "forbidden", "this wait is not yours to act on")
	}
	if !found || end.WaitingOn == "" {
		judgments, err := d.Registry.CurrentTurnJudgments()
		if err != nil {
			return turnWait{}, leadRef{}, nil, actionFailed(http.StatusInternalServerError, "registry_error", err.Error())
		}
		judgment, judged := judgments[session.ID]
		if !judged || judgment.TurnID != turnID {
			return turnWait{}, leadRef{}, nil, staleRequest()
		}
		wait.explicit, wait.judgment, wait.since, wait.what = false, judgment, judgment.EndedAt, judgedWords(&judgment)
	}
	return wait, hearer, told, nil
}

func (d *Daemon) snoozeTurnWait(ctx context.Context, session *surface.Session, requestID string, wait turnWait, hearer leadRef, told []leadRef, request *waitSnoozeRequest) (actionResult, error) {
	if request == nil {
		request = &waitSnoozeRequest{}
	}
	now := time.Now()
	until := now.Add(waitSnoozeDefault)
	var event *registry.WaitEvent
	switch {
	case request.Minutes != 0 && request.Until != nil:
		return actionResult{}, invalidRequest("snooze for minutes or until an event, not both")
	case request.Minutes != 0:
		if request.Minutes < waitSnoozeLeastMinutes || request.Minutes > waitSnoozeMostMinutes {
			return actionResult{}, invalidRequest(fmt.Sprintf("minutes is %d to %d", waitSnoozeLeastMinutes, waitSnoozeMostMinutes))
		}
		until = now.Add(time.Duration(request.Minutes) * time.Minute)
	case request.Until != nil:
		read, err := d.untilEvent(*request.Until, now, func(kind, target string) (*registry.WaitEvent, error) {
			if kind == registry.WaitEventTask {
				return d.snoozeTaskEvent(target)
			}
			return d.sharedWaitEvent(ctx, session, *request.Until, target)
		})
		if err != nil {
			return actionResult{}, invalidRequest(err.Error())
		}
		event, until = read, read.Deadline
	}
	if _, err := d.Registry.OpenTurnWait(wait.sessionID, wait.toldTurnID, wait.since); err != nil {
		return actionResult{}, actionFailed(http.StatusInternalServerError, "registry_error", err.Error())
	}
	snoozed, err := d.Registry.SnoozeTurnWait(wait.sessionID, wait.toldTurnID, hearer.sessionID, until, event, now)
	if err != nil {
		return actionResult{}, actionFailed(http.StatusInternalServerError, "registry_error", err.Error())
	}
	if !snoozed {
		return actionResult{}, staleRequest()
	}
	d.withdrawTurnWaitNotices(wait, told)
	result := map[string]any{"requestId": requestID, "outcome": "snoozed", "until": until.UTC().Format(time.RFC3339)}
	if event != nil {
		result["event"] = event.Label
	}
	return actionOK(map[string]any{"ok": true, "result": result}), nil
}

func (d *Daemon) snoozeTaskEvent(target string) (*registry.WaitEvent, error) {
	id, err := strconv.ParseInt(strings.TrimPrefix(target, "#"), 10, 64)
	if err != nil || id < 1 {
		return nil, refuse("invalid", "until.target for a task is its taskId.")
	}
	task, found, err := d.Registry.TaskByID(id)
	if err != nil {
		return nil, err
	}
	if !found {
		return nil, refuse("not_found", fmt.Sprintf("No task %d on the computer the waiting session runs on.", id))
	}
	if task.State != registry.TaskRunning {
		return nil, refuse("invalid", fmt.Sprintf("Task %d is already %s: nothing to snooze until.", id, task.State))
	}
	return &registry.WaitEvent{Kind: registry.WaitEventTask, Label: fmt.Sprintf("task %d", id), Task: id, Session: task.Child}, nil
}

// turnWaitSnoozeEnds says whether a snoozed wait's snooze is over: its time came, or the event it was snoozed until
// happened or ran out. A pull request or release is read by the pull request watcher, which ends the snooze itself.
func (d *Daemon) turnWaitSnoozeEnds(state registry.TurnWait, now time.Time) bool {
	if !state.SnoozedUntil.IsZero() && !now.Before(state.SnoozedUntil) {
		return true
	}
	if state.SnoozeEvent == nil {
		return false
	}
	_, happened, err := d.eventHappened("", state.SnoozeEvent)
	if err != nil {
		d.log.Printf("worker waits: read the event %s of %s was snoozed until: %s", state.SnoozeEvent.Label, d.resolveDisplay(state.SessionID), err)
	}
	return happened
}
