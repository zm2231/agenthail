package ledger

import (
	"fmt"
	"slices"
	"strings"
)

var workTransitions = map[WorkAction]struct {
	from []WorkState
	to   WorkState
}{
	WorkClaim:   {from: []WorkState{WorkOpen}, to: WorkInProgress},
	WorkBlock:   {from: []WorkState{WorkOpen, WorkInProgress}, to: WorkBlocked},
	WorkUnblock: {from: []WorkState{WorkBlocked}, to: WorkOpen},
	WorkSubmit:  {from: []WorkState{WorkInProgress}, to: WorkInReview},
	WorkApprove: {from: []WorkState{WorkInReview}, to: WorkDone},
	WorkReject:  {from: []WorkState{WorkInReview}, to: WorkInProgress},
	WorkReopen:  {from: []WorkState{WorkDone, WorkClosed}, to: WorkOpen},
	WorkHandoff: {from: []WorkState{WorkInProgress, WorkBlocked}, to: WorkOpen},
	WorkRelease: {from: []WorkState{WorkInProgress, WorkBlocked}, to: WorkOpen},
	WorkClose:   {from: []WorkState{WorkOpen, WorkInProgress, WorkBlocked, WorkInReview, WorkParked}, to: WorkClosed},
	WorkDelete:  {from: []WorkState{WorkOpen, WorkInProgress, WorkBlocked, WorkInReview, WorkDone, WorkClosed, WorkParked}, to: WorkDeleted},
	WorkPark:    {from: []WorkState{WorkOpen, WorkInProgress, WorkBlocked, WorkParked}, to: WorkParked},
	WorkUnpark:  {from: []WorkState{WorkParked}, to: WorkOpen},
	WorkRestore: {from: []WorkState{WorkDeleted}, to: WorkOpen},
}

func (b *Board) planWork(req WorkRequest, ids *idIssuer) (EventType, any, string, error) {
	switch req.Action {
	case WorkAdd:
		return b.planWorkAdd(req, ids)
	case WorkDep:
		return b.planWorkDep(req)
	case WorkUndep:
		return b.planWorkUndep(req)
	case WorkComment, WorkLog:
		return b.planWorkNote(req)
	case WorkEdit:
		return b.planWorkEdit(req)
	case WorkLink:
		return b.planWorkLink(req)
	case WorkTakeover:
		return b.planWorkTakeover(req)
	case WorkReviewPass:
		return b.planReviewPass(req)
	case WorkBrief:
		return b.planBrief(req)
	case WorkScope:
		return b.planWorkScope(req)
	case WorkProcedure:
		return b.planWorkProcedure(req)
	}
	transition, ok := workTransitions[req.Action]
	if !ok {
		return "", nil, "", refuse("unknown work action %q; use add, claim, block, unblock, park, unpark, scope, submit, approve, reject, review-pass, brief, reopen, handoff, release, takeover, dep, undep, comment or log", req.Action)
	}
	item := b.workItems[req.ItemID]
	if item == nil {
		return "", nil, "", refuse("%q is not a work item in %s", req.ItemID, req.ProjectKey)
	}
	if req.Action == WorkApprove || req.Action == WorkReject {
		if err := b.movedSince(req.Action, req.Submits, []string{item.ID}); err != nil {
			return "", nil, "", err
		}
	}
	if !slices.Contains(transition.from, item.State) {
		return "", nil, "", refuse("%s is %s; %s needs it %s", item.ID, item.State, req.Action, joinStates(transition.from))
	}
	switch req.Action {
	case WorkSubmit, WorkApprove, WorkClose, WorkDelete:
		if req.Action == WorkApprove && item.isFeature() {
			break
		}
		if err := b.refuseOpenChildren(item, req.Action); err != nil {
			return "", nil, "", err
		}
	case WorkReopen, WorkRestore:
		if err := b.refuseSettledParent(item, req.Action); err != nil {
			return "", nil, "", err
		}
	}
	payload := WorkItemStatePayload{ItemID: item.ID, FromState: item.State, ToState: transition.to, Actor: req.SessionID, Assignee: item.Assignee, Reason: strings.TrimSpace(req.Reason)}
	readback := fmt.Sprintf("%s %s (%s)", item.ID, transition.to, item.origin())
	switch req.Action {
	case WorkClaim:
		if open := b.openDeps(item); len(open) > 0 {
			return "", nil, "", refuse("%s waits on %s; claim it once they are done", item.ID, strings.Join(open, ", "))
		}
		payload.Assignee = req.SessionID
	case WorkBlock:
		if payload.Reason == "" {
			return "", nil, "", refuse("block needs --reason: what %s waits on", item.ID)
		}
		if item.State == WorkOpen {
			payload.Assignee = ""
		}
	case WorkSubmit:
		if item.Assignee != req.SessionID {
			return "", nil, "", refuse("%s is claimed by %s; only its assignee submits it", item.ID, item.Assignee)
		}
		if missing := b.submitMissing(item); len(missing) > 0 {
			return "", nil, "", refuse("%s is a %s and is not scoped yet; it still needs %s. Write them with: agenthail ledger work scope %s; a proposed example or preserve counts once the person adopts it", item.ID, item.Type, strings.Join(missing, "; "), item.ID)
		}
		if req.Brief != nil {
			brief, err := req.Brief.normalized()
			if err != nil {
				return "", nil, "", err
			}
			payload.Brief = &brief
			readback += briefWarning(brief)
		}
	case WorkApprove, WorkReject:
		if req.Action == WorkApprove && item.isFeature() {
			covers, err := b.featureCovers(req, item)
			if err != nil {
				return "", nil, "", err
			}
			payload.Covers = covers
			req.batch = append(req.batch, covers...)
		}
		reviewer, err := b.reviewer(req, item)
		if err != nil {
			return "", nil, "", err
		}
		if req.Action == WorkReject && payload.Reason == "" {
			return "", nil, "", refuse("reject needs --reason: what %s still needs", item.ID)
		}
		payload.Reviewer, payload.UtteranceID = reviewer, req.UtteranceID
		if req.UtteranceID != "" {
			payload.Batch = req.batch
		}
		readback += " reviewed by " + reviewer
		if req.Action == WorkApprove && (item.ClauseID != "" || b.coversAsked(payload.Covers)) && req.UtteranceID == "" {
			if err := approvableForThePerson(req, item); err != nil {
				return "", nil, "", err
			}
			payload.ReviewedFor = ReviewedForPerson
			readback += " for the person"
		}
		if len(payload.Covers) > 0 {
			readback += " with " + strings.Join(payload.Covers, ", ")
		}
	case WorkHandoff:
		if item.Assignee != req.SessionID {
			return "", nil, "", refuse("%s is claimed by %s; only its assignee hands it off", item.ID, item.Assignee)
		}
		handoff := req.Handoff
		handoff.By, handoff.To = req.SessionID, strings.TrimSpace(handoff.To)
		if handoff.To != "" {
			if handoff.To == req.SessionID {
				return "", nil, "", refuse("you already hold %s; hand it to another session", item.ID)
			}
			payload.Handoff, payload.Assignee, payload.ToState = &handoff, handoff.To, item.State
			readback = fmt.Sprintf("%s handed by %s to %s (%s)", item.ID, req.SessionID, handoff.To, item.origin())
			break
		}
		if req.Handoff.empty() {
			return "", nil, "", refuse("a handoff needs at least one of --done, --remaining, --decisions or --uncertain")
		}
		payload.Handoff, payload.Assignee = &handoff, ""
		readback = fmt.Sprintf("%s handed off by %s (%s), open for the next session", item.ID, req.SessionID, item.origin())
	case WorkRelease:
		if item.Assignee != req.SessionID {
			return "", nil, "", refuse("%s is claimed by %s; only its assignee releases it", item.ID, item.Assignee)
		}
		payload.Assignee = ""
		readback = fmt.Sprintf("%s released by %s (%s), open for the next session", item.ID, req.SessionID, item.origin())
	case WorkClose:
		word, evidence := closeReason(payload.Reason)
		readAsDone := ""
		if word != "" && word != workCloseDone && !slices.Contains(workCloseReasons, word) {
			word, evidence = workCloseDone, payload.Reason
			payload.Reason = workCloseDone + ": " + evidence
			last := len(workCloseReasons) - 1
			readAsDone = fmt.Sprintf(" (read as done; start the reason with %s or %s to close it as not done)", strings.Join(workCloseReasons[:last], ", "), workCloseReasons[last])
		}
		switch {
		case word == workCloseDone && (item.Assignee != "" || item.State == WorkInReview):
			return "", nil, "", refuse("%s is %s by %s; claimed work is finished through submit and review", item.ID, item.State, item.Assignee)
		case word == workCloseDone && item.ClauseID != "":
			return "", nil, "", refuse("%s is work the person asked for; it is finished through submit and review, where the lead approves it for them with live evidence", item.ID)
		case word == workCloseDone && evidence == "":
			return "", nil, "", refuse("close --reason done needs what finished %s, such as \"done: PR #12\" or a commit", item.ID)
		case word == workCloseDone:
			payload.ToState = WorkDone
			readback = fmt.Sprintf("%s done (%s): %s%s", item.ID, item.origin(), evidence, readAsDone)
		case !slices.Contains(workCloseReasons, word):
			return "", nil, "", refuse("close needs --reason: what finished %s (\"done: PR #12\"), or %s and why", item.ID, strings.Join(workCloseReasons, ", "))
		}
		payload.Assignee = ""
	case WorkPark:
		text, err := b.planPark(req, item, &payload)
		if err != nil {
			return "", nil, "", err
		}
		readback = text
	case WorkUnpark:
		readback = fmt.Sprintf("%s unparked, open for the next session (%s)", item.ID, item.origin())
	case WorkDelete, WorkRestore, WorkReopen:
		payload.Assignee = ""
	}
	return EventWorkItemState, payload, readback, nil
}

// planWorkAdd adds asked work under a live clause, or found work with no clause: work a session came across, which never enters the person's intent until it is linked.
func (b *Board) planWorkAdd(req WorkRequest, ids *idIssuer) (EventType, any, string, error) {
	if req.ClauseID != "" {
		if err := b.liveClause(req.ClauseID, req.ProjectKey); err != nil {
			return "", nil, "", err
		}
	}
	text, err := workTitle(req.Text)
	if err != nil {
		return "", nil, "", err
	}
	fields, err := req.Fields.normalized()
	if err != nil {
		return "", nil, "", err
	}
	if fields.Type == WorkIdea {
		return "", nil, "", refuse("an idea keeps the person's words: agenthail ledger attach <utterance> --as idea --clause \"<title>\"")
	}
	if fields.Type == WorkFeature {
		if err := featureGoal(text); err != nil {
			return "", nil, "", err
		}
	}
	if req.ClauseID != "" && fields.From != "" {
		return "", nil, "", refuse("--clause is asked work and --found-in is found work; give one")
	}
	if fields.From != "" && b.workItems[fields.From] == nil && b.clauses[fields.From] == nil {
		return "", nil, "", refuse("--found-in %q is not a work item or clause in %s", fields.From, req.ProjectKey)
	}
	if fields.Parent != "" {
		parent, err := b.checkParent("", fields.Parent, req.ProjectKey)
		if err != nil {
			return "", nil, "", err
		}
		if req.ClauseID != "" || fields.From != "" {
			return "", nil, "", refuse("a child takes its parent's clause, or is found in its parent; give --parent without --clause or --found-in")
		}
		fields.Parent = parent.ID
		if parent.ClauseID != "" && b.liveClause(parent.ClauseID, req.ProjectKey) == nil {
			req.ClauseID = parent.ClauseID
		} else {
			fields.From = parent.ID
		}
	}
	if fields.Parent == "" && fields.From != "" && req.ClauseID == "" {
		if feature := b.featureOf(fields.From); feature != nil && !feature.State.settled() {
			fields.Parent = feature.ID
		}
	}
	nudge := b.addNudge(fields)
	id, err := ids.next(EventWorkItem, "W")
	if err != nil {
		return "", nil, "", err
	}
	payload := WorkItemPayload{ItemID: id, ClauseID: req.ClauseID, Text: text, CreatedBy: req.SessionID, WorkFields: fields, Procedure: workProcedureVersion}
	under := ""
	if fields.Parent != "" {
		under = ", a child of " + fields.Parent
	}
	if req.ClauseID == "" {
		return EventWorkItem, payload, fmt.Sprintf("+%s found (%s %s)%s%s", id, fields.withDefaults().Type, fields.withDefaults().Priority, under, nudge), nil
	}
	return EventWorkItem, payload, fmt.Sprintf("+%s on %s%s%s", id, req.ClauseID, under, nudge), nil
}

func (b *Board) liveClause(id, projectKey string) error {
	c := b.clauses[id]
	if c == nil {
		return refuse("%q is not a clause in %s", id, projectKey)
	}
	if c.State == StateRejected || clauseFullyCut(c) {
		return refuse("%s is no longer in scope; work items hang off live clauses", c.ID)
	}
	return nil
}
