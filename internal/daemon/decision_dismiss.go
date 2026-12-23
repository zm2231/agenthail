package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"slices"
	"strconv"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

const (
	dismissDecisionAction = "dismiss-decision"
	dismissedParkWhy      = "dismissed by the person"
	dismissedDenial       = "The person dismissed this without answering"
)

var (
	errNotThePersonsDismissal = actionFailed(http.StatusForbidden, "forbidden", "only the person dismisses a decision")
	errOnlyQuestionsDismissed = actionFailed(http.StatusForbidden, "forbidden", "a session dismisses only an agent's question; the person dismisses the rest")
)

func sessionDismissal(request map[string]any) bool {
	action, _ := request["action"].(string)
	requestID, _ := request["requestId"].(string)
	workItem, _ := request["workItem"].(string)
	return action == dismissDecisionAction && strings.TrimSpace(requestID) != "" && (strings.TrimSpace(workItem) == "" || hostRef(request))
}

func hostRef(request map[string]any) bool {
	_, named := request["host"]
	return named
}

func dismissingSession(p principal) string {
	if p.Kind == principalSession {
		return p.Claimed
	}
	return strings.TrimPrefix(p.Claimed, "session ")
}

func reportedPark(request map[string]any) bool {
	action, _ := request["action"].(string)
	workItem, _ := request["workItem"].(string)
	_, named := request["host"]
	return action == dismissDecisionAction && strings.TrimSpace(workItem) != "" && named
}

// A parked card lives on the computer whose ledger reported it, whoever parked it; the receiver reads host "" as itself.
func (d *Daemon) routeReportedPark(request map[string]any) (*pairedHost, bool, error) {
	hostRef, _ := request["host"].(string)
	hostRef = strings.TrimSpace(hostRef)
	if hostRef == "" || d.isLocalHostRef(hostRef) {
		delete(request, "host")
		return nil, true, nil
	}
	host, found := d.pairedHost(hostRef)
	if !found {
		return nil, false, fmt.Errorf("%w %q", errUnknownHost, hostRef)
	}
	request["host"] = ""
	return host, true, nil
}

func (d *Daemon) doDismissDecision(ctx context.Context, p principal, request dashboardActionRequest) (actionResult, error) {
	forPerson := p.forThePerson()
	if !forPerson && (strings.TrimSpace(request.RequestID) == "" || strings.TrimSpace(request.WorkItem) != "" && !d.parkWaitsOnHostAsk(p, request.WorkItem, request.RequestID)) {
		return actionResult{}, errNotThePersonsDismissal
	}
	result := map[string]any{"outcome": "dismissed"}
	var err error
	switch workItem, requestID := strings.TrimSpace(request.WorkItem), strings.TrimSpace(request.RequestID); {
	case workItem != "":
		var told bool
		told, err = d.dismissParked(workItem, strings.TrimSpace(request.DismissedBy), strings.TrimSpace(request.Message))
		result["parkerTold"] = told
	case requestID != "":
		if session, lookupErr := d.Registry.Session(strings.TrimSpace(request.SessionID)); lookupErr == nil {
			if _, err := d.forwardedScope(*session, request); err != nil {
				return actionResult{}, err
			}
		}
		err = d.dismissRequest(ctx, p, strings.TrimSpace(request.SessionID), requestID, strings.TrimSpace(request.Message))
	default:
		err = d.dismissSessionDecision(ctx, strings.TrimSpace(request.SessionID))
	}
	if err != nil {
		return actionResult{}, err
	}
	d.publishCatalogPresence()
	d.decisions.poke()
	return actionOK(map[string]any{"ok": true, "result": result}), nil
}

func decisionStateKey(item decisionItem) string {
	key := item.Kind + "\x1f" + item.Reason + "\x1f" + strconv.FormatInt(item.Since.UnixMilli(), 10)
	if item.Kind == decisionTurn {
		key += "\x1f" + item.Key
	}
	return key
}

func (d *Daemon) decisionDismissals() map[string]string {
	dismissed, err := d.Registry.DecisionDismissals()
	if err != nil {
		d.log.Printf("decisions: read dismissals: %s", err)
	}
	return dismissed
}

func (d *Daemon) dismissSessionDecision(ctx context.Context, sessionID string) error {
	if sessionID == "" {
		return invalidRequest("sessionId is required")
	}
	rows, needs, _, err := d.settledRows(ctx)
	if err != nil {
		return actionFailed(http.StatusInternalServerError, "internal_error", err.Error())
	}
	queued, err := d.queuedBehind()
	if err != nil {
		return actionFailed(http.StatusInternalServerError, "internal_error", err.Error())
	}
	page := buildDecisions(decisionSources{rows: rows, needs: needs, queued: queued, requests: func(asking []dashboardSession) map[string]decisionRequests {
		return d.readDecisionRequests(ctx, asking)
	}})
	at := slices.IndexFunc(page.Decisions, func(item decisionItem) bool {
		return item.SessionID == sessionID && (item.Group == decisionStopped && item.WorkItem == "" || item.Kind == decisionTurn)
	})
	if at < 0 {
		if needs[sessionID].setAside != nil {
			return nil
		}
		return staleRequest()
	}
	item, key := page.Decisions[at], decisionStateKey(page.Decisions[at])
	if item.RequestError != "" {
		for _, row := range rows {
			if row.ID == sessionID {
				key = unreadKey(item, row)
			}
		}
	}
	if err := d.Registry.DismissDecision(sessionID, key, time.Now()); err != nil {
		return actionFailed(http.StatusInternalServerError, "registry_error", err.Error())
	}
	return nil
}

func (d *Daemon) dismissRequest(ctx context.Context, p principal, sessionID, requestID, note string) error {
	session, err := d.Registry.Session(sessionID)
	if err != nil {
		return actionFailed(http.StatusNotFound, "not_found", "session not found")
	}
	ask, found, err := d.Registry.Ask(requestID)
	if err != nil {
		return actionFailed(http.StatusInternalServerError, "registry_error", err.Error())
	}
	if !isAskID(requestID) || !found || ask.SessionID != session.ID || ask.State != registry.AskOpen {
		return staleRequest()
	}
	by := ""
	if !p.forThePerson() {
		if ask.Origin == registry.AskOriginDelivery && offersDeliveryDismiss(ask) {
			source := ""
			if p.Kind == principalHost {
				if source = dismissingSession(p); source == "" {
					return errOnlyQuestionsDismissed
				}
			}
			_, err := d.answerAsk(ctx, nil, session, ask.ID, surface.Response{Choices: []string{registry.DeliveryDismiss}}, p, source, "")
			return err
		}
		if ask.Origin != registry.AskOriginAgent {
			return errOnlyQuestionsDismissed
		}
		by = dismissingSession(p)
	}
	switch ask.Origin {
	case registry.AskOriginLedger:
		if handled, err := d.dismissLedgerDecision(ctx, ask, note); handled {
			return err
		}
	case registry.AskOriginPermission:
		return d.denyForThePerson(ctx, session, ask, p.actor())
	case registry.AskOriginDelivery:
		if offersDeliveryDismiss(ask) {
			_, err := d.answerDelivery(ctx, ask, surface.Response{Choices: []string{registry.DeliveryDismiss}}, registry.AskToPerson, p.actor())
			return err
		}
	case registry.AskOriginExtensionGrant:
		_, err := d.answerExtensionGrant(ctx, ask, surface.Response{Choices: []string{extensionGrantNo}}, p, registry.AskToPerson)
		return err
	case registry.AskOriginApproval:
		_, err := d.answerApproval(ctx, ask, surface.Response{Choices: []string{registry.ApprovalDeny}}, p, registry.AskToPerson)
		return err
	}
	remote, err := d.remotePersonParks(ask.ID)
	if err != nil {
		return actionFailed(http.StatusInternalServerError, "ledger_error", err.Error())
	}
	toldHere := false
	for _, park := range remote {
		told, err := d.forwardParkDismissal(ctx, p, park, ask.ID, by, note)
		if err != nil {
			return err
		}
		toldHere = toldHere || !told
	}
	if err := d.withdrawAskForThePerson(ask); err != nil {
		return err
	}
	if len(remote) > 0 {
		if toldHere {
			d.tellParkDismissed(personParked{key: remote[0].key, item: remote[0].item}, by, note)
		}
		return nil
	}
	parks, err := d.findPersonParks(func(item ledger.WorkItem) bool {
		q := item.Park.Person
		return q.AskID == ask.ID && (q.HostID == "" || q.HostID == d.localHost().ID)
	})
	if err != nil {
		d.log.Printf("parks waiting on %s: %s", ask.ID, err)
	}
	reparked := 0
	for _, park := range parks {
		if err := d.reparkForThePerson(park); err != nil {
			d.log.Printf("re-park %s after its ask was dismissed: %s", park.item.ID, err)
			continue
		}
		if reparked++; reparked == 1 {
			d.tellParkDismissed(park, by, note)
		}
	}
	if reparked == 0 && by != ask.SessionID {
		d.tellAskDismissed(ask, by, note)
	}
	return nil
}

type remotePark struct {
	owner, key string
	item       ledger.WorkItem
}

func (d *Daemon) remotePersonParks(askID string) ([]remotePark, error) {
	store := d.ledgerStore()
	keys, err := store.ProjectKeys()
	if err != nil {
		return nil, err
	}
	here := d.localHost().ID
	var found []remotePark
	for _, key := range keys {
		owner, err := store.RemoteOwner(key)
		if err != nil {
			return nil, err
		}
		if owner == "" {
			continue
		}
		board, err := store.Board(key)
		if err != nil {
			return nil, err
		}
		for _, entry := range board.Backlog(ledger.BacklogQuery{Kinds: []ledger.ParkKind{ledger.ParkPerson}}, time.Time{}, ledger.Readings{}) {
			if q := entry.Item.Park.Person; q.AskID == askID && q.HostID == here {
				found = append(found, remotePark{owner: owner, key: key, item: entry.Item})
			}
		}
	}
	return found, nil
}

// The owner reports whether it reached the parker, whose id may mean nothing on the owner.
// A session's dismissal reaches a remote park only for the ask that park waits on, which the owner checks.
func (d *Daemon) parkWaitsOnHostAsk(p principal, itemID, askID string) bool {
	if p.Kind != principalHost || p.HostID == "" || strings.TrimSpace(askID) == "" {
		return false
	}
	parks, err := d.findPersonParks(func(item ledger.WorkItem) bool { return item.ID == strings.TrimSpace(itemID) })
	if err != nil || len(parks) == 0 {
		return false
	}
	q := parks[0].item.Park.Person
	return q.AskID == strings.TrimSpace(askID) && q.HostID == p.HostID
}

func (d *Daemon) forwardParkDismissal(ctx context.Context, p principal, park remotePark, askID, by, note string) (bool, error) {
	host, found := d.pairedHost(park.owner)
	if !found {
		return false, actionFailed(http.StatusBadGateway, "bad_gateway", fmt.Sprintf("%s is parked in a ledger kept by host %s, which is not paired here", park.item.ID, park.owner))
	}
	if err := d.hostTransit(ctx, host); err != nil {
		return false, err
	}
	if err := incompatibleHost(host); err != nil {
		return false, err
	}
	request := map[string]any{"action": dismissDecisionAction, "workItem": park.item.ID, "host": "", "sessionId": park.item.Park.Session, "requestId": askID}
	if note != "" {
		request["message"] = note
	}
	if name := d.dismisserName(by); name != "" {
		request["dismissedBy"] = name
	}
	body, err := json.Marshal(request)
	if err != nil {
		return false, actionFailed(http.StatusInternalServerError, "internal_error", err.Error())
	}
	reply := d.forwardHostAction(ctx, p, "", host, request, body)
	if reply.Status == http.StatusNotFound {
		return true, nil
	}
	if reply.Status != http.StatusOK {
		return false, actionFailed(http.StatusBadGateway, "bad_gateway", fmt.Sprintf("host %s did not dismiss %s: %s", host.record.Name, park.item.ID, strings.TrimSpace(string(reply.Body))))
	}
	var answer struct {
		Result struct {
			ParkerTold bool `json:"parkerTold"`
		} `json:"result"`
	}
	_ = json.Unmarshal(reply.Body, &answer)
	return answer.Result.ParkerTold, nil
}

func (d *Daemon) tellAskDismissed(ask registry.Ask, by, note string) {
	d.tellDismissed(ask.SessionID, askDismissedNotice(askTitle(ask), d.dismisserName(by), note), "decision-dismissed:"+ask.ID)
}

func (d *Daemon) dismisserName(by string) string {
	if by == "" {
		return ""
	}
	return d.resolveDisplay(by)
}

func askDismissedNotice(title, by, note string) string {
	who := "The person"
	if by != "" {
		who = by
	}
	if note != "" {
		return fmt.Sprintf("[agenthail] %s closed your question %q: %s", who, title, note)
	}
	if by == "" {
		return fmt.Sprintf("[agenthail] The person dismissed your question %q without answering. Go on with your own judgment.", title)
	}
	return fmt.Sprintf("[agenthail] %s dismissed your question %q without answering.", by, title)
}

func offersDeliveryDismiss(ask registry.Ask) bool {
	return len(ask.Questions) > 0 && slices.ContainsFunc(ask.Questions[0].Options, func(option registry.AskOption) bool { return option.ID == registry.DeliveryDismiss })
}

func askTitle(ask registry.Ask) string {
	if title := strings.TrimSpace(ask.Title); title != "" || len(ask.Questions) == 0 {
		return title
	}
	return ask.Questions[0].Question
}

func (d *Daemon) withdrawAskForThePerson(ask registry.Ask) error {
	withdrawn, err := d.Registry.DismissAsk(ask.ID, time.Now())
	if err != nil {
		return actionFailed(http.StatusInternalServerError, "registry_error", err.Error())
	}
	if !withdrawn {
		return staleRequest()
	}
	if ask.RoutedTo != registry.AskToPerson {
		d.withdrawAskNotices(ask.ID, ask.RoutedTo)
	}
	d.sendWithdraws()
	d.publishAsk(ask.SessionID)
	return nil
}

func (d *Daemon) denyForThePerson(ctx context.Context, session *surface.Session, ask registry.Ask, actor string) error {
	adapter, err := d.adapters().For(session)
	if err != nil {
		return conflict(err.Error())
	}
	responder, err := d.permissionResponder(ctx, adapter, session, ask)
	if err != nil {
		return err
	}
	ctx, cancel := context.WithTimeout(ctx, surfaceOperationTimeout)
	defer cancel()
	state, err := responder.Requests(ctx, session)
	if err != nil {
		return actionFailed(http.StatusBadGateway, "bad_gateway", err.Error())
	}
	if _, open := openRequest(state, ask.Ref); !open {
		d.observeAfterAnswer(adapter, session)
		return staleRequest()
	}
	decision := surface.Decision{Behavior: "deny", Message: dismissedDenial}
	_, err = d.applyPermission(ctx, adapter, responder, session, ask, decision, askAnswer(decision), registry.AskToPerson, actor)
	return err
}

type personParked struct {
	key  string
	item ledger.WorkItem
}

func (d *Daemon) findPersonParks(match func(ledger.WorkItem) bool) ([]personParked, error) {
	store := d.ledgerStore()
	keys, err := store.ProjectKeys()
	if err != nil {
		return nil, err
	}
	var found []personParked
	for _, key := range keys {
		if owner, err := store.RemoteOwner(key); err != nil || owner != "" {
			continue
		}
		board, err := store.Board(key)
		if err != nil {
			continue
		}
		for _, entry := range board.Backlog(ledger.BacklogQuery{Kinds: []ledger.ParkKind{ledger.ParkPerson}}, time.Time{}, ledger.Readings{}) {
			if match(entry.Item) {
				found = append(found, personParked{key: key, item: entry.Item})
			}
		}
	}
	return found, nil
}

func (d *Daemon) dismissParked(itemID, by, note string) (bool, error) {
	parks, err := d.findPersonParks(func(item ledger.WorkItem) bool { return item.ID == itemID })
	if err != nil {
		return false, actionFailed(http.StatusInternalServerError, "ledger_error", err.Error())
	}
	if len(parks) == 0 {
		return false, actionFailed(http.StatusNotFound, "not_found", itemID+" is not parked on the person here")
	}
	if err := d.reparkForThePerson(parks[0]); err != nil {
		return false, err
	}
	d.withdrawParkAsk(*parks[0].item.Park.Person)
	return d.tellParkDismissed(parks[0], by, note), nil
}

func (d *Daemon) reparkForThePerson(found personParked) error {
	parker := found.item.Park.Session
	if parker == "" {
		parker = surface.PersonSessionID
	}
	park := ledger.Park{Kind: ledger.ParkLater, Why: dismissedParkWhy}
	if _, err := d.ledgerStore().Work(ledger.WorkRequest{ProjectKey: found.key, SessionID: parker, Action: ledger.WorkPark, ItemID: found.item.ID, Park: &park}, time.Now()); err != nil {
		var refusal *ledger.Refusal
		if errors.As(err, &refusal) {
			return conflict(refusal.Reason)
		}
		return actionFailed(http.StatusInternalServerError, "ledger_error", err.Error())
	}
	d.ledgerChanged(found.key)
	return nil
}

func (d *Daemon) tellParkDismissed(found personParked, by, note string) bool {
	item := found.item
	if item.Park.Session == "" {
		return false
	}
	who := "The person"
	if name := d.dismisserName(by); name != "" {
		who = name
	}
	said := fmt.Sprintf("[agenthail] %s dismissed %s (%s) without answering.", who, ledger.ShortID(item.ID), item.Park.Person.Question)
	if note != "" {
		said = fmt.Sprintf("[agenthail] %s closed %s (%s): %s", who, ledger.ShortID(item.ID), item.Park.Person.Question, note)
	}
	return d.tellDismissed(item.Park.Session, said+fmt.Sprintf(" It is parked as later.\nIts id is %s.", item.ID), parkDismissKey(found.key, item))
}

func (d *Daemon) withdrawParkAsk(question ledger.ParkQuestion) {
	if question.AskID == "" || question.HostID != "" && question.HostID != d.localHost().ID {
		return
	}
	ask, found, err := d.Registry.Ask(question.AskID)
	if err != nil || !found || ask.State != registry.AskOpen {
		return
	}
	if err := d.withdrawAskForThePerson(ask); err != nil {
		d.log.Printf("withdraw %s of a dismissed park: %s", ask.ID, err)
	}
}

func parkDismissKey(key string, item ledger.WorkItem) string {
	parkedAt := int64(0)
	if timeline := item.Timeline; len(timeline) > 0 {
		parkedAt = timeline[len(timeline)-1].At.UnixNano()
	}
	return fmt.Sprintf("decision-dismissed:%s:%s:%d", key, item.ID, parkedAt)
}

func (d *Daemon) tellDismissed(sessionID, message, key string) bool {
	if _, err := d.sendNotice(noticeRecipient{sessionID: sessionID, role: "asker"}, message, key); err != nil {
		d.log.Printf("tell %s the person dismissed its decision: %s", d.resolveDisplay(sessionID), err)
		return false
	}
	return true
}
