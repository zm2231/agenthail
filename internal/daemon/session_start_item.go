package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"strings"
	"sync"
	"time"

	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/projectresolve"
	"github.com/zm2231/agenthail/internal/surface"
)

type startItem struct {
	ProjectKey string `json:"projectKey"`
	Owner      string `json:"owner"`
	ItemID     string `json:"itemId"`
	Text       string `json:"text"`
	From       string `json:"from,omitempty"`
}

const startItemHeldCode = "item_held"

// A forwarded request carries the startItem the starter's host resolved;
// one sent by anyone else is dropped.
func (d *Daemon) resolveStartItem(ctx context.Context, request map[string]any) error {
	if action, _ := request["action"].(string); action != "session-create" {
		return nil
	}
	if _, fromHost := requestingHost(ctx); fromHost {
		return nil
	}
	delete(request, "startItem")
	asked, _ := request["item"].(string)
	asked = strings.TrimSpace(asked)
	if asked == "" {
		return nil
	}
	if kind, _ := request["surface"].(string); kind != string(surface.KindClaude) && kind != string(surface.KindCodex) {
		return invalidRequest("item is for a Claude or Codex session")
	}
	creator, _ := request["sourceSessionId"].(string)
	resolved, err := d.lookupStartItem(strings.TrimSpace(creator), asked)
	if err != nil {
		return err
	}
	request["startItem"] = resolved
	return nil
}

func (d *Daemon) lookupStartItem(creator, asked string) (startItem, error) {
	if creator == "" {
		return startItem{}, invalidRequest("item needs the session that starts this one; the item is looked up in its project")
	}
	session, err := d.Registry.Session(creator)
	if err != nil {
		return startItem{}, invalidRequest(fmt.Sprintf("sourceSessionId %s is not a session here", creator))
	}
	project, err := d.sessionProject(*session)
	if err != nil {
		return startItem{}, err
	}
	key, err := projectresolve.LedgerKey(d.Registry, project)
	if err != nil {
		return startItem{}, err
	}
	if key == "" {
		return startItem{}, invalidRequest("the starting session is not in a project with a ledger, so it has no work item " + asked)
	}
	board, err := d.ledgerStore().Board(key)
	if err != nil {
		return startItem{}, err
	}
	item, found := board.WorkItem(asked)
	if !found {
		return startItem{}, invalidRequest(fmt.Sprintf("%s is not a work item in %s", asked, key))
	}
	owner, err := d.ledgerStore().RemoteOwner(key)
	if err != nil {
		return startItem{}, err
	}
	if owner == "" {
		owner = d.hostIdentity().ID
	}
	resolved := startItem{ProjectKey: key, Owner: owner, ItemID: item.ID, Text: item.Text}
	switch {
	case item.State == ledger.WorkOpen:
		if waits := board.OpenDeps(item.ID); len(waits) > 0 {
			return startItem{}, actionFailed(http.StatusConflict, startItemHeldCode, fmt.Sprintf("%s waits on %s; start a session for it once they are done", item.ID, strings.Join(waits, ", ")))
		}
	case item.Assignee == creator && (item.State == ledger.WorkInProgress || item.State == ledger.WorkBlocked):
		resolved.From = creator
	case item.Assignee == creator && item.State == ledger.WorkInReview:
		return startItem{}, actionFailed(http.StatusConflict, startItemHeldCode, fmt.Sprintf("%s is in review and you hold it; start its reviewer without item, since a reviewer approves or rejects work it does not hold", item.ID))
	case item.Held():
		return startItem{}, actionFailed(http.StatusConflict, startItemHeldCode, fmt.Sprintf("%s is %s, held by %s; it can be handed to a new session only by its holder, or released or taken over first", item.ID, item.State, item.Assignee))
	default:
		return startItem{}, actionFailed(http.StatusConflict, startItemHeldCode, fmt.Sprintf("%s is %s; a new session can start on open work, or on work you hold", item.ID, item.State))
	}
	return resolved, nil
}

func (d *Daemon) takeStartItem(ctx context.Context, sessionID, creator string, item startItem) error {
	request := ledger.WorkRequest{ProjectKey: item.ProjectKey, ItemID: item.ItemID, SessionID: sessionID, Action: ledger.WorkClaim}
	if creator != "" {
		request.Reason = "started for this item by " + creator
	}
	if item.From != "" {
		request.SessionID, request.Action, request.Reason = item.From, ledger.WorkHandoff, ""
		request.Handoff = ledger.Handoff{To: sessionID}
	}
	d.startHolds.add(sessionID, item.ItemID, time.Now())
	if err := d.writeStartItem(ctx, item.Owner, request); err != nil {
		d.startHolds.take(sessionID, time.Now())
		return actionFailed(http.StatusConflict, startItemHeldCode, fmt.Sprintf("%s could not take %s: %s", sessionID, item.ItemID, err))
	}
	return nil
}

// writeStartItem writes as the daemon, not through the session checks of
// the ledger routes: the starter may be a session on another host, which
// this host does not know by the id the ledger records.
func (d *Daemon) writeStartItem(ctx context.Context, owner string, request ledger.WorkRequest) error {
	if err := d.startItemReachable(request.ProjectKey, owner); err != nil {
		return err
	}
	if owner == d.hostIdentity().ID {
		_, err := d.ledgerStore().Work(request, time.Now())
		return err
	}
	body, err := json.Marshal(request)
	if err != nil {
		return err
	}
	reply, failure := d.writeAtLedgerOwner(ctx, owner, request.ProjectKey, "/api/v1/ledger/work", body)
	if failure != nil {
		return failure
	}
	if reply.status >= http.StatusMultipleChoices {
		var refusal struct {
			Error struct{ Message string } `json:"error"`
		}
		if json.Unmarshal(reply.body, &refusal) != nil || refusal.Error.Message == "" {
			return fmt.Errorf("the ledger's owner answered %d", reply.status)
		}
		return errors.New(refusal.Error.Message)
	}
	return nil
}

func startItemMessage(item startItem, message string) string {
	note := ledger.HeldNote([]ledger.WorkItem{{ID: item.ItemID, Text: item.Text}}, true)
	return note + "\n\n" + message
}

// The start context right after the first message leaves these items out;
// a later start, after a compaction, lists them again.
type startHolds struct {
	mu    sync.Mutex
	items map[string]startHold
}

type startHold struct {
	at    time.Time
	items map[string]bool
}

const startHoldWindow = 2 * time.Minute

func (s *startHolds) add(sessionID, itemID string, now time.Time) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.items == nil {
		s.items = map[string]startHold{}
	}
	for id, hold := range s.items {
		if now.Sub(hold.at) > startHoldWindow {
			delete(s.items, id)
		}
	}
	hold, found := s.items[sessionID]
	if !found {
		hold = startHold{at: now, items: map[string]bool{}}
	}
	hold.items[itemID] = true
	s.items[sessionID] = hold
}

func (s *startHolds) take(sessionID string, now time.Time) map[string]bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	hold, found := s.items[sessionID]
	delete(s.items, sessionID)
	if !found || now.Sub(hold.at) > startHoldWindow {
		return nil
	}
	return hold.items
}

func (d *Daemon) startItemReachable(key, owner string) error {
	here, err := d.ledgerStore().RemoteOwner(key)
	if err != nil {
		return err
	}
	if here == "" {
		here = d.hostIdentity().ID
	}
	if here != owner {
		return fmt.Errorf("the ledger for %s is kept on %s, but this host keeps it on %s, so the session's log would not reach the item; point this host's ledger for the project at %s first", key, d.hostName(owner), d.hostName(here), d.hostName(owner))
	}
	return nil
}

func (d *Daemon) hostName(id string) string {
	if id == d.hostIdentity().ID {
		return "this host"
	}
	if host, found := d.pairedHost(id); found {
		return host.record.Name
	}
	return id
}
