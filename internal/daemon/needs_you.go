package daemon

import (
	"fmt"

	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/hosts"
)

const attentionTurn = "turn"

// rowNeed is what a session asks of the person now. Its row shows attention, and Needs you lists decision, or held
// under the hearer that holds it; a decision of an asking row waits on reading its open requests.
type rowNeed struct {
	attention *daemonapi.SessionAttention
	decision  *decisionItem
	held      *leadHandledItem
	asking    bool
	heldBy    string
	setAside  *decisionItem
}

type needSources struct {
	hearer     func(dashboardSession) (decisionHearer, bool)
	waitHearer func(dashboardSession, map[string]dashboardSession) (decisionHearer, bool)
	dismissed  map[string]string
	workTitle  func(ledgerKey, itemID string) string
}

// needOf is the one rule for whether a session needs the person: its row's attention, label and scope, and its
// place in Needs you, all follow it. A mirrored row is decided by its own host.
func (s needSources) needOf(row dashboardSession, rows map[string]dashboardSession) rowNeed {
	shown := row.Attention
	if _, _, remote := hosts.Split(row.ID); remote {
		return ownersNeed(row)
	}
	if shown == nil || shown.Kind == daemonapi.AttentionReplacedRequest {
		need := s.waitingTurn(row, rows)
		if need.decision == nil && need.held == nil && need.setAside == nil {
			need.attention = shown
		}
		return need
	}
	if shown.Kind == "request" && s.hearer != nil {
		if hearer, ok := s.hearer(row); ok && hearerHolds(rows, hearer.sessionID) {
			return rowNeed{held: &leadHandledItem{SessionID: row.ID, ProjectID: projectIDOf(row), HeldBy: hearer.sessionID, Role: hearer.role, Reason: shown.Reason, Since: decisionSince(row)}}
		}
	}
	if shown.Kind == "request" || shown.Kind == AttentionAsk {
		item := decisionItem{Key: answerKey(row, shown), SessionID: row.ID, ProjectID: projectIDOf(row), Kind: shown.Kind, Reason: shown.Reason, Since: decisionSince(row)}
		if shown.Kind == AttentionAsk && row.Ask != nil && row.Ask.WorkItem != "" {
			item.WorkItem, item.LedgerKey = row.Ask.WorkItem, row.Ask.LedgerKey
			if s.workTitle != nil {
				item.WorkTitle = s.workTitle(item.LedgerKey, item.WorkItem)
			}
		}
		if s.dismissed[row.ID] == unreadKey(item, row) {
			return rowNeed{setAside: &item}
		}
		return rowNeed{attention: shown, decision: &item, asking: true}
	}
	item := decisionItem{Key: "stopped:" + row.ID, Group: decisionStopped, SessionID: row.ID, ProjectID: projectIDOf(row), Kind: shown.Kind, Reason: shown.Reason, Since: decisionSince(row)}
	if s.dismissedNow(item) {
		return rowNeed{setAside: &item}
	}
	return rowNeed{attention: shown, decision: &item}
}

func ownersNeed(row dashboardSession) rowNeed {
	need := rowNeed{attention: row.Attention, heldBy: row.HeldByName}
	if row.HeldBy != "" {
		need.held = &leadHandledItem{SessionID: row.ID, ProjectID: projectIDOf(row), HeldBy: row.HeldBy}
	}
	if row.SetAside != "" {
		need.setAside = &decisionItem{SessionID: row.ID, Kind: row.SetAside}
	}
	return need
}

// A wait its hearer hears stays with the hearer while it can act, as a worker's prompts do.
func (s needSources) waitingTurn(row dashboardSession, rows map[string]dashboardSession) rowNeed {
	end, state := row.EndTurn, row.TurnState
	if row.Archived || state == nil || state.State != turnWaitingPerson && state.State != turnWaitingWork {
		return rowNeed{}
	}
	if state.Source != turnSourceEndTurn {
		if state.State != turnWaitingPerson {
			return rowNeed{}
		}
		return s.listedTurn(decisionItem{Key: "turn:" + row.ID + ":" + state.TurnID, Group: decisionWaiting, SessionID: row.ID, ProjectID: projectIDOf(row), Kind: decisionTurn, Reason: state.Reason, Since: decisionSince(row)})
	}
	if !end.waits() || state.Parked {
		return rowNeed{}
	}
	if state.State == turnWaitingWork {
		if s.waitHearer == nil {
			return rowNeed{}
		}
		hearer, ok := s.waitHearer(row, rows)
		if ok {
			return rowNeed{held: &leadHandledItem{SessionID: row.ID, ProjectID: projectIDOf(row), HeldBy: hearer.sessionID, Role: hearer.role, Reason: end.WaitingOn, Since: end.EndedAt, WorkItem: end.WorkItem, LedgerKey: end.LedgerKey}}
		}
	}
	reason := end.WaitingOn
	if state.State == turnWaitingPerson {
		reason = state.Reason
	}
	item := decisionItem{Key: "turn:" + row.ID + ":" + end.TurnID, Group: decisionWaiting, SessionID: row.ID, ProjectID: projectIDOf(row), Kind: decisionTurn, Reason: reason, Since: end.EndedAt, WorkItem: end.WorkItem, LedgerKey: end.LedgerKey}
	if item.WorkItem != "" && s.workTitle != nil {
		item.WorkTitle = s.workTitle(item.LedgerKey, item.WorkItem)
	}
	return s.listedTurn(item)
}

func (s needSources) listedTurn(item decisionItem) rowNeed {
	if s.dismissedNow(item) {
		return rowNeed{setAside: &item}
	}
	return rowNeed{attention: &daemonapi.SessionAttention{Kind: attentionTurn, Reason: item.Reason}, decision: &item}
}

// unreadKey is the state a person sets aside when a session's requests cannot be read. It names what decides whether
// they can be, so the requests come back once they can be read and answered again.
func unreadKey(item decisionItem, row dashboardSession) string {
	answerable := row.WaitingOn != nil && row.WaitingOn.Answerable
	return fmt.Sprintf("%s\x1funread\x1f%t\x1f%s\x1f%t\x1f%s\x1f%t", decisionStateKey(item), row.ReadOnly, row.Transport, answerable, row.Status, row.Ended)
}

func (s needSources) dismissedNow(item decisionItem) bool {
	key, dismissed := s.dismissed[item.SessionID]
	return dismissed && key == decisionStateKey(item)
}

// settleNeeds decides each presented row's need against the others, since whether a hearer holds a wait depends on
// the hearer's own row, and shows it on the row.
func settleNeeds(rows []dashboardSession, sources needSources) map[string]rowNeed {
	byID := make(map[string]dashboardSession, len(rows))
	for _, row := range rows {
		byID[row.ID] = row
	}
	needs := make(map[string]rowNeed, len(rows))
	for i := range rows {
		needs[rows[i].ID] = sources.settle(&rows[i], byID)
	}
	return needs
}

// settle decides a presented row's need against the other rows and shows it on the row.
func (s needSources) settle(row *dashboardSession, rows map[string]dashboardSession) rowNeed {
	need := s.needOf(*row, rows)
	if need.held != nil && need.heldBy == "" {
		need.heldBy = hearerLabel(*need.held, rows)
	}
	need.apply(row)
	return need
}

func (n rowNeed) holder() string {
	if n.held == nil {
		return ""
	}
	return n.held.HeldBy
}

func (n rowNeed) setAsideKind() string {
	if n.setAside == nil {
		return ""
	}
	return n.setAside.Kind
}

func hearerLabel(held leadHandledItem, rows map[string]dashboardSession) string {
	if alias := rows[held.HeldBy].Alias; alias != "" {
		return "@" + alias
	}
	if held.Role == "spawner" {
		return "the session that started it"
	}
	return "its lead"
}

// apply makes the row's label say what its attention says: a request a hearer holds waits on that hearer, a replaced
// lead's request is not the person's, a wait on the person reads as one even while messages queue for the session, its
// process is closed or it cannot be reached, and a wait the person set aside no longer reads as needing them.
func (n rowNeed) apply(row *dashboardSession) {
	row.Attention, row.HeldBy, row.HeldByName, row.SetAside = n.attention, n.holder(), n.heldBy, n.setAsideKind()
	if row.Display == nil {
		return
	}
	display := *row.Display
	switch {
	case n.heldBy != "" && display.Kind == "waiting":
		display.Label = "Waiting on " + n.heldBy
	case n.attention != nil && n.attention.Kind == daemonapi.AttentionReplacedRequest:
		display.Label = "Replaced lead's request"
	case n.attention != nil && n.attention.Kind == attentionTurn && display.Kind == "queued":
		display.Kind, display.Label = "idle", "Needs you"
	case n.attention != nil && n.attention.Kind == attentionTurn && (display.Kind == "offline" || display.Kind == "unavailable"):
		if display.Detail != "" {
			display.Detail = display.Label + " · " + display.Detail
		} else {
			display.Detail = display.Label
		}
		display.Kind, display.Label = "idle", "Needs you"
	case n.setAside != nil && n.setAside.Kind == decisionTurn && display.Kind == "idle":
		display.Label = "Set aside"
	}
	row.Display = &display
}
