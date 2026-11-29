package daemon

import (
	"sort"
	"time"

	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/ledger"
)

const (
	decisionStopped = "stopped"
	decisionHolding = "holding"
	decisionWaiting = "waiting"
)

const (
	decisionTurn   = "turn"
	decisionReview = "review"
)

var decisionGroupOrder = map[string]int{decisionStopped: 0, decisionHolding: 1, decisionWaiting: 2, decisionReview: 3}

type decisionItem struct {
	Key          string              `json:"key"`
	Group        string              `json:"group"`
	SessionID    string              `json:"sessionId"`
	ProjectID    string              `json:"projectId,omitempty"`
	Kind         string              `json:"kind"`
	Reason       string              `json:"reason"`
	Since        time.Time           `json:"since,omitzero"`
	Answerable   bool                `json:"answerable"`
	Requests     []openRequestView   `json:"requests,omitempty"`
	RequestError string              `json:"requestError,omitempty"`
	HoldsUp      []string            `json:"holdsUp,omitempty"`
	WorkItem     string              `json:"workItem,omitempty"`
	WorkTitle    string              `json:"workTitle,omitempty"`
	LedgerKey    string              `json:"ledgerKey,omitempty"`
	Phase        ledger.Phase        `json:"phase,omitempty"`
	Proof        *ledger.ProofCounts `json:"proof,omitempty"`
	PRs          []ledgerPagePR      `json:"prs,omitempty"`
	ProjectName  string              `json:"projectName,omitempty"`
	Reviews      []reviewView        `json:"reviews,omitempty"`
}

type leadHandledItem struct {
	SessionID string    `json:"sessionId"`
	ProjectID string    `json:"projectId,omitempty"`
	HeldBy    string    `json:"heldBy"`
	Role      string    `json:"role"`
	Reason    string    `json:"reason"`
	Since     time.Time `json:"since,omitzero"`
	WorkItem  string    `json:"workItem,omitempty"`
	LedgerKey string    `json:"ledgerKey,omitempty"`
}

type decisionsPage struct {
	Decisions    []decisionItem    `json:"decisions"`
	LeadHandling []leadHandledItem `json:"leadHandling"`
}

type decisionHearer struct {
	sessionID string
	role      string
}

type decisionSources struct {
	needSources
	rows []dashboardSession
	// needs are the rows' needs as the session view settled them; without them each is decided here.
	needs    map[string]rowNeed
	requests func([]dashboardSession) map[string]decisionRequests
	queued   map[string][]string
	parked   func([]dashboardSession) []decisionItem
	reviews  func([]dashboardSession) reviewQueue
}

type decisionRequests struct {
	requests []openRequestView
	err      error
}

type askingDecision struct {
	row  dashboardSession
	item decisionItem
}

func buildDecisions(sources decisionSources) decisionsPage {
	byID := make(map[string]dashboardSession, len(sources.rows))
	for _, row := range sources.rows {
		byID[row.ID] = row
	}
	page := decisionsPage{Decisions: []decisionItem{}, LeadHandling: []leadHandledItem{}}
	var asking []askingDecision
	for _, row := range sources.rows {
		if _, _, remote := hosts.Split(row.ID); remote {
			continue
		}
		need, settled := sources.needs[row.ID]
		if !settled {
			need = sources.needOf(row, byID)
		}
		switch {
		case need.held != nil:
			page.LeadHandling = append(page.LeadHandling, *need.held)
		case need.asking:
			item := *need.decision
			item.HoldsUp = sources.queued[row.ID]
			asking = append(asking, askingDecision{row: row, item: item})
		case need.decision != nil:
			page.Decisions = append(page.Decisions, *need.decision)
		}
	}
	read := map[string]decisionRequests{}
	if len(asking) > 0 {
		rows := make([]dashboardSession, len(asking))
		for i, a := range asking {
			rows[i] = a.row
		}
		read = sources.requests(rows)
	}
	for _, a := range asking {
		item := a.item
		answer := read[a.row.ID]
		switch {
		case answer.err != nil:
			item.Key, item.Group, item.RequestError = "stopped:"+a.row.ID, decisionStopped, answer.err.Error()
			if sources.dismissed[a.row.ID] == unreadKey(item, a.row) {
				continue
			}
		case len(answer.requests) == 0:
			continue
		default:
			item.Answerable, item.Requests = true, answer.requests
			item.Group = decisionWaiting
			if len(item.HoldsUp) > 0 {
				item.Group = decisionHolding
			}
		}
		page.Decisions = append(page.Decisions, item)
	}
	if sources.parked != nil {
		page.Decisions = append(page.Decisions, sources.parked(sources.rows)...)
	}
	if sources.reviews != nil {
		queue := sources.reviews(sources.rows)
		page.Decisions = append(page.Decisions, queue.batches...)
		page.LeadHandling = append(page.LeadHandling, queue.held...)
	}
	sort.SliceStable(page.Decisions, func(i, j int) bool {
		a, b := page.Decisions[i], page.Decisions[j]
		if a.Group != b.Group {
			return decisionGroupOrder[a.Group] < decisionGroupOrder[b.Group]
		}
		if !a.Since.Equal(b.Since) {
			return a.Since.Before(b.Since)
		}
		if a.SessionID != b.SessionID {
			return a.SessionID < b.SessionID
		}
		return a.WorkItem < b.WorkItem
	})
	sort.SliceStable(page.LeadHandling, func(i, j int) bool {
		a, b := page.LeadHandling[i], page.LeadHandling[j]
		if !a.Since.Equal(b.Since) {
			return a.Since.Before(b.Since)
		}
		if a.SessionID != b.SessionID {
			return a.SessionID < b.SessionID
		}
		if a.LedgerKey != b.LedgerKey {
			return a.LedgerKey < b.LedgerKey
		}
		return a.WorkItem < b.WorkItem
	})
	return page
}

func answerKey(row dashboardSession, shown *daemonapi.SessionAttention) string {
	if shown.Kind == AttentionAsk && row.Ask != nil {
		return "ask:" + row.Ask.ID
	}
	return "request:" + row.ID
}

func asksForAnswer(shown *daemonapi.SessionAttention) bool {
	return shown != nil && (shown.Kind == "request" || shown.Kind == AttentionAsk)
}

// A lead holds a prompt only while it can act and is not itself waiting on the person.
func hearerHolds(rows map[string]dashboardSession, id string) bool {
	hearer, live := liveRow(rows, id)
	if !live || hearer.TurnState != nil && hearer.TurnState.State == turnWaitingPerson {
		return false
	}
	return !asksForAnswer(rowAttention(hearer))
}

func liveRow(rows map[string]dashboardSession, id string) (dashboardSession, bool) {
	row, known := rows[id]
	return row, known && !row.Archived && row.Display != nil && row.Display.Kind != "unavailable"
}

func decisionSince(row dashboardSession) time.Time {
	if row.WaitingOn != nil && !row.WaitingOn.Since.IsZero() {
		return row.WaitingOn.Since
	}
	if row.Ask != nil && !row.Ask.AskedAt.IsZero() {
		return row.Ask.AskedAt
	}
	return row.LastActive
}

func projectIDOf(row dashboardSession) string {
	if row.Project == nil {
		return ""
	}
	return row.Project.ID
}
