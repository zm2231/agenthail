package daemon

import (
	"context"
	"database/sql"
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
// ask window. The hearer's own state never moves it, since a hearer busy or itself waiting on the person still gets to it.
// The wait moves to the person only when the hearer passes it on with a reason, or cannot be reached (unreachableHearer);
// a wait moved because its hearer could not be reached goes back to it once it can be.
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
			for _, key := range turnWaitNoticeKeys(wait.sessionID, wait.toldTurnID, hearer.sessionID) {
				standing[key] = true
			}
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
		// A parked wait was carried on by a turn its hearer may have started by answering: once the hearer has messaged
		// the worker since the wait first ended, it is neither told again, though that answer withdrew its notice, nor reminded.
		if wait.parked && d.turnWaitAnswered(wait, target) {
			continue
		}
		if !d.tellTurnWaitHearer(wait, target, false) {
			if !named {
				d.escalateTurnWait(wait, target.label()+" could not be told", told, now)
			}
			continue
		}
		d.remindTurnWait(wait, target, window, now)
	}
	d.withdrawLapsedTurnWaitNotices(standing)
}

// standRunOnWait keeps the notices of a wait standing while its worker runs the turn after the one that ended with it,
// as a worker held to a goal does at once: that turn may carry the wait on. A hearer that has answered the worker since
// the wait began has its notice withdrawn.
func (d *Daemon) standRunOnWait(row dashboardSession, end registry.TurnEnd, leads leadDirectory, standing map[string]bool) {
	told := leads.hearersOf(row.ID, row.Project)
	if end.WaitingFor != "" {
		told = leads.waitTargets(row.ID, row.Project, end.WaitingFor)
	}
	wait := turnWait{sessionID: row.ID, toldTurnID: end.WaitOrigin, parked: true, since: end.WaitSince, answeredBy: end.WaitAnsweredBy}
	for _, hearer := range told {
		if d.turnWaitAnswered(wait, hearer) {
			continue
		}
		for _, key := range turnWaitNoticeKeys(wait.sessionID, wait.toldTurnID, hearer.sessionID) {
			standing[key] = true
		}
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

// A wait still open after the window reminds its hearer once.
func (d *Daemon) remindTurnWait(wait turnWait, hearer leadRef, window time.Duration, now time.Time) {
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

// A first notice withdrawn before it was delivered, as when its wait moved to the person, told no one, so a wait back
// with its hearer is told once more under its own key.
func turnWaitRetoldKey(sessionID, turnID, hearerID string) string {
	return turnWaitNoticeKey(sessionID, turnID, hearerID, false) + "-retold"
}

func turnWaitNoticeKeys(sessionID, turnID, hearerID string) []string {
	return []string{turnWaitNoticeKey(sessionID, turnID, hearerID, false), turnWaitRetoldKey(sessionID, turnID, hearerID), turnWaitNoticeKey(sessionID, turnID, hearerID, true)}
}

// tellTurnWaitHearer queues the hearer's notice once per wait, hearer and reminder; it reports false only when it could not be queued.
func (d *Daemon) tellTurnWaitHearer(wait turnWait, hearer leadRef, again bool) bool {
	target, mcp := d.askAddress(wait.sessionID, hearer.sessionID)
	message := turnWaitNotice(d.resolveDisplay(wait.sessionID), target, wait.turnID, wait.what, mcp, again)
	key := turnWaitNoticeKey(wait.sessionID, wait.toldTurnID, hearer.sessionID, again)
	if !again && d.noticeWithdrawn(key) {
		key = turnWaitRetoldKey(wait.sessionID, wait.toldTurnID, hearer.sessionID)
	}
	if _, err := d.sendNotice(noticeRecipient{sessionID: hearer.sessionID, role: "lead"}, message, key); err != nil {
		d.log.Printf("worker waits: tell %s that %s is waiting: %s", d.resolveDisplay(hearer.sessionID), d.resolveDisplay(wait.sessionID), err)
		return false
	}
	return true
}

func (d *Daemon) noticeWithdrawn(key string) bool {
	used, err := d.Registry.DeliveryKeyUsed(key)
	if err != nil || !used {
		return false
	}
	stands, err := d.Registry.DeliveryKeyStands(key)
	return err == nil && !stands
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
		for _, key := range turnWaitNoticeKeys(wait.sessionID, wait.toldTurnID, hearer.sessionID) {
			if _, err := d.Registry.CancelPendingByKey(key); err != nil {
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
	hearer, ok := firstActing(told, func(id string) bool { return id == by && !d.coordinator().Archived(id) })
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
