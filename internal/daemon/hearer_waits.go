package daemon

import (
	"context"
	"errors"
	"fmt"
	"net/http"
	"slices"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

const turnWaitRequestPrefix = "turn:"

// A worker's wait stays with its hearer, as its asks do: the hearer is told when the wait appears and reminded once after the
// ask window. The wait moves to the person only when the hearer passes it on with a reason, or cannot act on it: it is gone,
// archived, unavailable or itself waiting on the person.
func (d *Daemon) sweepLeadWaits(ctx context.Context, now time.Time) {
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
	standing := map[string]bool{}
	if !anyLeadWaitCandidate(ends, judgments) {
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
	gone := d.coordinator().Gone
	running := func(id string) bool { return !gone(id) }
	for _, row := range rows {
		state := row.TurnState
		if _, _, remote := hosts.Split(row.ID); remote || row.Archived || state == nil || !state.OnLead || state.TurnID == "" {
			continue
		}
		explicit := state.Source == turnSourceEndTurn
		judgment, judged := judgments[row.ID]
		wait := turnWait{sessionID: row.ID, turnID: state.TurnID, toldTurnID: state.TurnID, explicit: explicit, judgment: judgment}
		switch {
		case explicit && row.EndTurn != nil:
			wait.since, wait.what = row.EndTurn.EndedAt, row.EndTurn.WaitingOn
			if state.Parked {
				wait.toldTurnID, wait.since, wait.parked, wait.answeredBy = row.EndTurn.WaitOrigin, row.EndTurn.WaitSince, true, row.EndTurn.WaitAnsweredBy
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
			for _, again := range []bool{false, true} {
				standing[turnWaitNoticeKey(wait.sessionID, wait.toldTurnID, hearer.sessionID, again)] = true
			}
		}
		if named {
			d.sweepNamedWait(wait, told, window, now)
			continue
		}
		// A worker awaiting a hearer's reply asks the person nothing: it moves only once no hearer is left to reply.
		if state.Source == turnSourceFacts {
			if _, ok := leads.actingHearerOf(row.ID, row.Project, running); !ok {
				d.escalateTurnWait(wait, state.Reason+" can't answer now", told, now)
			}
			continue
		}
		hearer, ok := leads.actingHearerOf(row.ID, row.Project, func(id string) bool { return running(id) && hearerHolds(byID, d.publicSessionID(id)) })
		if !ok {
			d.escalateTurnWait(wait, state.Reason+" can't answer now", told, now)
			continue
		}
		if !d.tellTurnWaitHearer(wait, hearer, false) {
			d.escalateTurnWait(wait, hearer.label()+" could not be told", told, now)
			continue
		}
		d.remindTurnWait(wait, hearer, window, now)
	}
	d.withdrawLapsedTurnWaitNotices(standing)
}

// A wait on a session stays with it while it is busy or itself waits on the person, since it will get to it; an offline
// session's notice reopens it. It passes to the next session only when one is gone or its computer has not answered for
// the whole reminder window, and to the person, saying why, only when none is left.
func (d *Daemon) sweepNamedWait(wait turnWait, targets []leadRef, window time.Duration, now time.Time) {
	why := ""
	target, ok := firstActing(targets, func(id string) bool {
		reason := d.unreachableWaitTarget(id, window, now)
		if why == "" {
			why = reason
		}
		return reason == ""
	})
	if !ok {
		if len(targets) > 0 && why != "" {
			why = targets[0].label() + why
		}
		d.escalateTurnWait(wait, why, targets, now)
		return
	}
	if !d.tellTurnWaitHearer(wait, target, false) {
		return
	}
	d.remindTurnWait(wait, target, window, now)
}

// A wait still open after the window reminds its hearer once. A parked wait was carried on by a turn its hearer may
// have started by answering: once the hearer has messaged the worker since the wait first ended, it is not reminded.
func (d *Daemon) remindTurnWait(wait turnWait, hearer leadRef, window time.Duration, now time.Time) {
	if wait.parked && d.turnWaitAnswered(wait, hearer) {
		return
	}
	if now.Sub(wait.since) >= window {
		d.tellTurnWaitHearer(wait, hearer, true)
	}
}

// The answer is read from delivery history, which keeps only recent deliveries, so it is recorded on the wait as soon
// as a sweep sees it and carried on with the wait from then.
func (d *Daemon) turnWaitAnswered(wait turnWait, hearer leadRef) bool {
	senders := []string{hearer.sessionID}
	if public := d.publicSessionID(hearer.sessionID); public != hearer.sessionID {
		senders = append(senders, public)
	}
	for _, sender := range senders {
		if slices.Contains(wait.answeredBy, sender) {
			return true
		}
	}
	answered, err := d.Registry.MessagedSince(wait.sessionID, senders, wait.since)
	if err != nil {
		d.log.Printf("worker waits: read whether %s answered %s: %s", d.resolveDisplay(hearer.sessionID), d.resolveDisplay(wait.sessionID), err)
		return true
	}
	if answered {
		if err := d.Registry.MarkWaitAnswered(wait.sessionID, wait.toldTurnID, hearer.sessionID); err != nil {
			d.log.Printf("worker waits: record that %s answered %s: %s", d.resolveDisplay(hearer.sessionID), d.resolveDisplay(wait.sessionID), err)
		}
	}
	return answered
}

// unreachableWaitTarget says why a session cannot be told of a wait, after its label, or "" when it can.
func (d *Daemon) unreachableWaitTarget(sessionID string, window time.Duration, now time.Time) string {
	if d.coordinator().Gone(sessionID) {
		return " was archived or removed"
	}
	hostID, _, remote := hosts.Split(sessionID)
	if !remote {
		return ""
	}
	host, err := d.Registry.Host(hostID)
	if errors.Is(err, registry.ErrHostNotFound) {
		return " is on a computer no longer paired"
	}
	last := host.LastContact()
	if err != nil || host.State == hostStateConnected || last.IsZero() || now.Sub(last) < window {
		return ""
	}
	return " is on a computer that has not answered since " + last.UTC().Format("15:04 UTC on Jan 2")
}

// A parked wait's hearer was told of it under the turn that first ended with it, toldTurnID; any other wait's is its own.
type turnWait struct {
	sessionID, turnID string
	toldTurnID        string
	parked            bool
	answeredBy        []string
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
		if judgment.LeadEscalated.IsZero() && (judgment.State == turnWaitingPerson || len(judgment.Facts.AskedOf) > 0 || len(judgment.Facts.Awaiting) > 0) {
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
		if standing[key] {
			continue
		}
		if _, err := d.Registry.CancelPendingByKey(key); err != nil {
			d.log.Printf("worker waits: withdraw the notice %s: %s", key, err)
		}
	}
}

const turnWaitNoticePrefix = "turn-wait-"

func turnWaitNoticeKey(sessionID, turnID, hearerID string, again bool) string {
	key := turnWaitNoticePrefix + sessionID + "-" + turnID + "-" + hearerID
	if again {
		key += "-again"
	}
	return key
}

// tellTurnWaitHearer queues the hearer's notice once per wait, hearer and reminder; it reports false only when it could not be queued.
func (d *Daemon) tellTurnWaitHearer(wait turnWait, hearer leadRef, again bool) bool {
	target, mcp := d.askAddress(wait.sessionID, hearer.sessionID)
	message := turnWaitNotice(d.resolveDisplay(wait.sessionID), target, wait.turnID, wait.what, mcp, again)
	if _, err := d.sendNotice(noticeRecipient{sessionID: hearer.sessionID, role: "lead"}, message, turnWaitNoticeKey(wait.sessionID, wait.toldTurnID, hearer.sessionID, again)); err != nil {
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
	pass := fmt.Sprintf(`agenthail answer %s escalate --request %s%s --reason "<why the person must decide>"`, target, turnWaitRequestPrefix, turnID)
	if mcp {
		answer = fmt.Sprintf(`agenthail_send {"target":%q,"message":"<your answer>"}`, target)
		pass = fmt.Sprintf(`agenthail_answer {"requestId":%q,"sessionId":%q,"decision":"escalate","message":"<why the person must decide>"}`, turnWaitRequestPrefix+turnID, target)
	}
	return fmt.Sprintf("%s\nAnswer it: %s. Its next turn clears the wait.\nOnly if the person must decide, pass it to them, saying why: %s", header, answer, pass)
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
	for _, hearer := range told {
		for _, again := range []bool{false, true} {
			if _, err := d.Registry.CancelPendingByKey(turnWaitNoticeKey(wait.sessionID, wait.toldTurnID, hearer.sessionID, again)); err != nil {
				d.log.Printf("worker waits: withdraw the notice of %s turn %s: %s", d.resolveDisplay(wait.sessionID), wait.turnID, err)
			}
		}
	}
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

// passOnTurnWait is a hearer handing a worker's wait to the person, with its reason; only a hearer still running may.
func (d *Daemon) passOnTurnWait(session *surface.Session, requestID string, response surface.Response, p principal, source string) (actionResult, error) {
	turnID := strings.TrimPrefix(requestID, turnWaitRequestPrefix)
	if !slices.Equal(response.Choices, []string{askEscalate}) {
		return actionResult{}, invalidRequest("answer a wait by sending the session a message; escalate, with a reason, passes it to the person")
	}
	reason := oneLine(response.Message)
	if reason == "" {
		return actionResult{}, invalidRequest("say in message why the person must decide")
	}
	by := ""
	switch {
	case p.Kind == principalHost && source != "":
		by = source
	case p.Kind == principalSession && !p.ForPerson:
		by = p.Claimed
	default:
		return actionResult{}, invalidRequest("the person answers a wait in the session; only its hearer passes it on")
	}
	project, err := d.sessionProject(*session)
	if err != nil {
		return actionResult{}, actionFailed(http.StatusInternalServerError, "registry_error", err.Error())
	}
	leads, err := d.loadLeadDirectory()
	if err != nil {
		return actionResult{}, actionFailed(http.StatusInternalServerError, "registry_error", err.Error())
	}
	told := leads.hearersOf(session.ID, project)
	wait := turnWait{sessionID: session.ID, turnID: turnID, toldTurnID: turnID, explicit: true}
	end, found, err := d.Registry.CompletedTurnEnd(session.ID, turnID)
	if err != nil {
		return actionResult{}, actionFailed(http.StatusInternalServerError, "registry_error", err.Error())
	}
	if found && end.WaitingOn != "" && end.WaitingFor != "" {
		told = leads.waitTargets(session.ID, project, end.WaitingFor)
	}
	if found && end.WaitOrigin != "" {
		wait.toldTurnID = end.WaitOrigin
	}
	hearer, ok := firstActing(told, func(id string) bool { return id == by && !d.coordinator().Gone(id) })
	if !ok {
		return actionResult{}, actionFailed(http.StatusForbidden, "forbidden", "this wait is not yours to pass on")
	}
	if !found || end.WaitingOn == "" {
		judgments, err := d.Registry.CurrentTurnJudgments()
		if err != nil {
			return actionResult{}, actionFailed(http.StatusInternalServerError, "registry_error", err.Error())
		}
		judgment, judged := judgments[session.ID]
		if !judged || judgment.TurnID != turnID {
			return actionResult{}, staleRequest()
		}
		wait.explicit, wait.judgment = false, judgment
	}
	if !d.escalateTurnWait(wait, hearer.label()+": "+reason, told, time.Now()) {
		return actionResult{}, staleRequest()
	}
	return actionOK(map[string]any{"ok": true, "result": map[string]any{"requestId": requestID, "outcome": "escalated", "routedTo": registry.AskToPerson}}), nil
}
