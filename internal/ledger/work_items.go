package ledger

import (
	"encoding/json"
	"fmt"
	"strings"
	"time"
)

type WorkState string

const (
	WorkOpen       WorkState = "open"
	WorkInProgress WorkState = "in_progress"
	WorkBlocked    WorkState = "blocked"
	WorkInReview   WorkState = "in_review"
	WorkDone       WorkState = "done"
	WorkClosed     WorkState = "closed"
	WorkParked     WorkState = "parked"
	WorkDeleted    WorkState = "deleted"
)

// settled is a state nothing waits on: done through review, closed without it, or deleted.
func (s WorkState) settled() bool { return s == WorkDone || s == WorkClosed || s == WorkDeleted }

type WorkAction string

const (
	WorkAdd        WorkAction = "add"
	WorkClaim      WorkAction = "claim"
	WorkBlock      WorkAction = "block"
	WorkUnblock    WorkAction = "unblock"
	WorkSubmit     WorkAction = "submit"
	WorkApprove    WorkAction = "approve"
	WorkReject     WorkAction = "reject"
	WorkReopen     WorkAction = "reopen"
	WorkHandoff    WorkAction = "handoff"
	WorkRelease    WorkAction = "release"
	WorkDep        WorkAction = "dep"
	WorkUndep      WorkAction = "undep"
	WorkComment    WorkAction = "comment"
	WorkLog        WorkAction = "log"
	WorkEdit       WorkAction = "edit"
	WorkLink       WorkAction = "link"
	WorkClose      WorkAction = "close"
	WorkDelete     WorkAction = "delete"
	WorkRestore    WorkAction = "restore"
	WorkPark       WorkAction = "park"
	WorkUnpark     WorkAction = "unpark"
	WorkTakeover   WorkAction = "takeover"
	WorkProof      WorkAction = "proof"
	WorkReviewPass WorkAction = "review-pass"
	WorkBrief      WorkAction = "brief"
)

type Handoff struct {
	Done      []string `json:"done,omitempty"`
	Remaining []string `json:"remaining,omitempty"`
	Decisions []string `json:"decisions,omitempty"`
	Uncertain []string `json:"uncertain,omitempty"`
	By        string   `json:"by,omitempty"`
	To        string   `json:"to,omitempty"`
}

func (h Handoff) empty() bool {
	return len(h.Done)+len(h.Remaining)+len(h.Decisions)+len(h.Uncertain) == 0
}

type WorkItem struct {
	ID       string `json:"id"`
	ClauseID string `json:"clauseId,omitempty"`
	Text     string `json:"text"`
	WorkFields
	ImportedFrom  string            `json:"importedFrom,omitempty"`
	State         WorkState         `json:"state"`
	Assignee      string            `json:"assignee,omitempty"`
	DoneBy        string            `json:"doneBy,omitempty"`
	CreatedBy     string            `json:"createdBy"`
	CreatedAt     time.Time         `json:"createdAt"`
	Reason        string            `json:"reason,omitempty"`
	Reviewer      string            `json:"reviewer,omitempty"`
	ReviewedFor   string            `json:"reviewedFor,omitempty"`
	DependsOn     []string          `json:"dependsOn,omitempty"`
	Children      []string          `json:"children,omitempty"`
	Handoff       *Handoff          `json:"handoff,omitempty"`
	Park          *Park             `json:"park,omitempty"`
	Timeline      []WorkEntry       `json:"timeline,omitempty"`
	Phase         Phase             `json:"phase,omitempty"`
	PhaseSince    time.Time         `json:"phaseSince,omitzero"`
	Proof         []ProofStep       `json:"proof,omitempty"`
	ReviewPass    *ReviewPass       `json:"reviewPass,omitempty"`
	Brief         *Brief            `json:"brief,omitempty"`
	Questions     []ItemQuestion    `json:"questions,omitempty"`
	Procedure     int               `json:"procedure,omitempty"`
	Sections      map[string]string `json:"sections,omitempty"`
	Assumptions   []Assumption      `json:"assumptions,omitempty"`
	AssumptionSeq int               `json:"assumptionSeq,omitempty"`
	ScopeMissing  []string          `json:"scopeMissing,omitempty"`
	Submit        int               `json:"submit,omitempty"`
	proofIssued   int
	round         int
}

type WorkRequest struct {
	ProjectKey  string         `json:"projectKey"`
	SessionID   string         `json:"sessionId"`
	Action      WorkAction     `json:"action"`
	ClauseID    string         `json:"clauseId,omitempty"`
	ItemID      string         `json:"itemId,omitempty"`
	ItemIDs     []string       `json:"itemIds,omitempty"`
	Text        string         `json:"text,omitempty"`
	Reason      string         `json:"reason,omitempty"`
	DependsOn   string         `json:"dependsOn,omitempty"`
	UtteranceID string         `json:"utteranceId,omitempty"`
	Handoff     Handoff        `json:"handoff,omitempty"`
	Park        *Park          `json:"park,omitempty"`
	ForSession  string         `json:"forSession,omitempty"`
	LogType     string         `json:"logType,omitempty"`
	Fields      WorkFields     `json:"fields,omitempty"`
	Change      WorkChange     `json:"change,omitempty"`
	Takeover    *Takeover      `json:"takeover,omitempty"`
	Proof       *ProofWrite    `json:"proof,omitempty"`
	Brief       *Brief         `json:"brief,omitempty"`
	Scope       *ScopeWrite    `json:"scope,omitempty"`
	Procedure   []string       `json:"procedure,omitempty"`
	Submits     map[string]int `json:"submits,omitempty"`
	// ConfirmNew is an agent's word that an add is not a repeat of the similar items it was shown.
	ConfirmNew bool `json:"confirmNew,omitempty"`
	// AsLead is a write by the project's lead on an item it does not hold; the daemon refuses it from anyone else before the ledger sees it.
	AsLead bool `json:"asLead,omitempty"`
	// ByLead marks an asLead write by the project's lead itself, not a session
	// it started. The daemon sets it and overwrites any value a request carries.
	ByLead bool `json:"byLead,omitempty"`
	batch  []string
	// Source marks a log the daemon writes itself; a request from outside
	// cannot set it.
	Source string `json:"-"`
}

type WorkResult struct {
	Item     WorkItem      `json:"item"`
	Items    []WorkItem    `json:"items,omitempty"`
	Readback string        `json:"readback"`
	Guidance string        `json:"guidance,omitempty"`
	Similar  []SimilarItem `json:"similar,omitempty"`
}

type WorkDepPayload struct {
	ItemID    string `json:"itemId"`
	DependsOn string `json:"dependsOn"`
	Actor     string `json:"actor"`
}

func (s *Store) Work(req WorkRequest, now time.Time) (WorkResult, error) {
	if req.ProjectKey == "" || req.SessionID == "" {
		return WorkResult{}, refuse("project and acting session are required")
	}
	if len(req.Submits) > 0 && req.Action != WorkApprove && req.Action != WorkReject {
		return WorkResult{}, refuse("submits names what a review read; only approve and reject take it")
	}
	if req.Action == WorkProof {
		return s.workProof(req, now)
	}
	if len(req.ItemIDs) > 0 {
		return s.workBatch(req, now)
	}
	board, release, err := s.lockBoard(req.ProjectKey)
	if err != nil {
		return WorkResult{}, err
	}
	defer release()
	return s.workLocked(board, req, now)
}

func (s *Store) workLocked(board *Board, req WorkRequest, now time.Time) (WorkResult, error) {
	id, readback, covers := req.ItemID, "", []string(nil)
	err := s.commitPlanned(board, req.ProjectKey, req.SessionID, now, func(board *Board, ids *idIssuer) (EventType, any, error) {
		req = board.canonicalWorkRefs(req)
		id = req.ItemID
		typ, payload, text, err := board.planWork(req, ids)
		switch p := payload.(type) {
		case WorkItemPayload:
			id = p.ItemID
		case WorkItemStatePayload:
			covers = p.Covers
		}
		readback = text
		return typ, payload, err
	})
	if err == nil {
		err = s.catchUp(board, req.ProjectKey)
	}
	if err != nil {
		return WorkResult{}, err
	}
	item, _ := board.WorkItem(id)
	result := WorkResult{Item: item, Readback: "intent ledger: " + readback}
	if len(covers) > 0 {
		result.Items = []WorkItem{item}
		for _, id := range covers {
			child, _ := board.WorkItem(id)
			result.Items = append(result.Items, child)
		}
	}
	if req.Action == WorkClaim {
		result.Guidance = HolderGuidance(item.ID, false)
	}
	return result, nil
}

func joinStates(states []WorkState) string {
	names := make([]string, len(states))
	for i, s := range states {
		names[i] = string(s)
	}
	return strings.Join(names, " or ")
}

func (b *Board) applyWorkItem(event Event) error {
	var p WorkItemPayload
	if err := json.Unmarshal(event.Payload, &p); err != nil {
		return err
	}
	item := &WorkItem{ID: p.ItemID, ClauseID: p.ClauseID, Text: p.Text, WorkFields: p.WorkFields.withDefaults(), State: WorkOpen, CreatedBy: p.CreatedBy, Procedure: p.Procedure,
		Timeline: []WorkEntry{{At: event.CreatedAt, Actor: p.CreatedBy, Kind: "created", Text: p.Text, State: WorkOpen}}}
	if h := p.History; h != nil {
		item.ImportedFrom, item.State, item.Reason, item.Reviewer, item.Handoff = p.ImportedFrom, h.State, h.Reason, h.Reviewer, h.Handoff
		if h.Park != nil {
			park := h.Park.clone()
			item.Park = &park
		}
		item.Timeline[0].At = h.CreatedAt
		item.Timeline = append(append(item.Timeline, importedTimeline(h.Timeline)...),
			WorkEntry{At: event.CreatedAt, Actor: event.ActorSessionID, Kind: "imported", Text: "from " + p.ImportedFrom, State: h.State})
	}
	item.CreatedAt = event.CreatedAt
	item.refreshPhase()
	b.workItems[p.ItemID] = item
	b.adoptChild(item.Parent, item.ID)
	if c := b.clauses[p.ClauseID]; c != nil && p.ClauseID != "" {
		c.WorkItems = append(c.WorkItems, item)
	}
	return nil
}

func (b *Board) applyWorkItemState(event Event) error {
	var p WorkItemStatePayload
	if err := json.Unmarshal(event.Payload, &p); err != nil {
		return err
	}
	item := b.workItems[p.ItemID]
	if item == nil {
		return nil
	}
	item.State, item.Assignee, item.Reason = p.ToState, p.Assignee, p.Reason
	item.Reviewer, item.ReviewedFor, item.ReviewPass = p.Reviewer, p.ReviewedFor, nil
	if p.ToState == WorkInReview && p.FromState != WorkInReview {
		item.DoneBy = p.Actor
		if p.Takeover != nil {
			item.DoneBy = p.Takeover.Holder
		}
	}
	switch {
	case p.Brief != nil:
		brief := *p.Brief
		brief.By, brief.At = p.Actor, event.CreatedAt
		item.Brief = &brief
	case p.FromState == WorkInReview && p.ToState == WorkInProgress:
		item.Brief = nil
	}
	if p.Handoff != nil && !p.Handoff.empty() {
		item.Handoff = p.Handoff
	}
	switch {
	case p.Park != nil:
		item.Park = p.Park
	case p.FromState == WorkParked:
		item.Park = nil
	}
	item.Timeline = append(item.Timeline, WorkEntry{At: event.CreatedAt, Actor: p.Actor, Kind: "state", State: p.ToState, Text: stateEntryText(p), Assignee: p.Assignee})
	item.refreshPhase()
	for _, id := range p.Covers {
		child := b.workItems[id]
		if child == nil || child.State != WorkInReview {
			continue
		}
		child.State, child.Reviewer, child.ReviewedFor, child.ReviewPass = p.ToState, p.Reviewer, p.ReviewedFor, nil
		child.Timeline = append(child.Timeline, WorkEntry{At: event.CreatedAt, Actor: p.Actor, Kind: "state", State: p.ToState, Text: stateEntryText(WorkItemStatePayload{Reviewer: p.Reviewer, ReviewedFor: p.ReviewedFor}) + " with " + item.ID, Assignee: child.Assignee})
		child.refreshPhase()
	}
	return nil
}

func stateEntryText(p WorkItemStatePayload) string {
	var parts []string
	if p.Takeover != nil {
		parts = append(parts, takeoverText(*p.Takeover))
	}
	if p.Reason != "" {
		parts = append(parts, p.Reason)
	}
	switch {
	case p.ReviewedFor != "":
		parts = append(parts, "approved by "+p.Reviewer+" for the "+p.ReviewedFor)
	case p.Reviewer != "":
		parts = append(parts, "reviewed by "+p.Reviewer)
	}
	if p.Park != nil {
		parts = append(parts, fmt.Sprintf("parked (%s): %s", p.Park.Kind, p.Park.Summary()))
	}
	if h := p.Handoff; h != nil && h.To != "" {
		parts = append(parts, "handed to "+h.To)
	}
	if h := p.Handoff; h != nil && !h.empty() {
		parts = append(parts, fmt.Sprintf("handoff: done %q, remaining %q, decisions %q, uncertain %q", h.Done, h.Remaining, h.Decisions, h.Uncertain))
	}
	return strings.Join(parts, "; ")
}

func (b *Board) applyWorkDep(event Event) error {
	var p WorkDepPayload
	if err := json.Unmarshal(event.Payload, &p); err != nil {
		return err
	}
	if item := b.workItems[p.ItemID]; item != nil {
		item.DependsOn = append(item.DependsOn, p.DependsOn)
		item.Timeline = append(item.Timeline, WorkEntry{At: event.CreatedAt, Actor: p.Actor, Kind: "dep", Text: "waits on " + p.DependsOn})
	}
	return nil
}

func (b *Board) WorkItems() []WorkItem {
	b.mu.RLock()
	defer b.mu.RUnlock()
	out := make([]WorkItem, 0, len(b.workItems))
	for _, item := range b.workItems {
		out = append(out, b.view(item))
	}
	return out
}

// HasActiveWork reports whether any item is open, in progress, blocked or in
// review.
func (b *Board) HasActiveWork() bool {
	b.mu.RLock()
	defer b.mu.RUnlock()
	for _, item := range b.workItems {
		if !item.State.settled() && item.State != WorkParked {
			return true
		}
	}
	return false
}
