package daemon

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/projectresolve"
	"github.com/zm2231/agenthail/internal/testkit"
)

func TestASessionStartedForAWorkItemHoldsItFromItsFirstTurn(t *testing.T) {
	f := newMCPCodexFixture(t)
	p := addLedgerProject(t, f.registry, "proj-items", "items-key")
	root, err := projectresolve.CanonicalCatalogPath(p.dir)
	if err != nil {
		t.Fatal(err)
	}
	code, created := f.action(t, map[string]any{"action": "session-create", "surface": "codex", "message": "lead the work", "cwd": root})
	parent, _ := created["session"].(map[string]any)
	parentID, _ := parent["id"].(string)
	if code >= 300 || parentID == "" {
		t.Fatalf("create the lead: status=%d %v", code, created)
	}
	starts := f.lifecycle.Daemon().Calls("thread/start")
	parentToken := codexBearer(starts[len(starts)-1])
	work := func(req ledger.WorkRequest) ledger.WorkItem {
		t.Helper()
		req.ProjectKey = p.key
		result, err := p.store.Work(req, time.Now())
		if err != nil {
			t.Fatalf("%s: %v", req.Action, err)
		}
		return result.Item
	}
	open := work(ledger.WorkRequest{SessionID: parentID, Action: ledger.WorkAdd, Text: "open work"})
	mine := work(ledger.WorkRequest{SessionID: parentID, Action: ledger.WorkAdd, Text: "the lead's work"})
	theirs := work(ledger.WorkRequest{SessionID: parentID, Action: ledger.WorkAdd, Text: "another session's work"})
	work(ledger.WorkRequest{SessionID: parentID, Action: ledger.WorkClaim, ItemID: mine.ID})
	work(ledger.WorkRequest{SessionID: "someone-else", Action: ledger.WorkClaim, ItemID: theirs.ID})

	startFor := func(item, request string) (map[string]any, bool) {
		return f.create(t, parentToken, map[string]any{"surface": "codex", "cwd": root, "message": "do the work", "item": item, "clientRequestId": request})
	}
	itemNow := func(id string) ledger.WorkItem {
		board, err := p.store.Board(p.key)
		if err != nil {
			t.Fatal(err)
		}
		item, _ := board.WorkItem(id)
		return item
	}
	childOf := func(out map[string]any) string {
		session, _ := out["session"].(map[string]any)
		id, _ := session["id"].(string)
		return id
	}

	out, refused := startFor(open.ID, "open")
	child := childOf(out)
	if refused || child == "" || out["item"] != open.ID {
		t.Fatalf("start on open work: refused=%v out=%v", refused, out)
	}
	if got := itemNow(open.ID); got.State != ledger.WorkInProgress || got.Assignee != child {
		t.Fatalf("open work after the start: state=%s assignee=%s, want in_progress held by %s", got.State, got.Assignee, child)
	}
	first := ""
	for _, call := range f.lifecycle.Daemon().Calls("turn/start") {
		if text := fmt.Sprint(call); strings.Contains(text, "do the work") {
			first = text
		}
	}
	if !strings.Contains(first, "You hold "+open.ID) || !strings.Contains(first, "Log to "+open.ID) {
		t.Fatalf("the first turn does not tell the session it holds %s and to log to it: %s", open.ID, first)
	}
	checkpoint := func() []ledger.WorkItem {
		recorder := httptest.NewRecorder()
		f.daemon.apiLedgerCheckpointHandler(recorder, httptest.NewRequest(http.MethodPost, "/api/v1/ledger/checkpoint", strings.NewReader(`{"sessionId":"`+child+`","start":true}`)))
		var reply ledgerCheckpointResponse
		if err := json.Unmarshal(recorder.Body.Bytes(), &reply); err != nil {
			t.Fatalf("checkpoint reply %q: %v", recorder.Body.String(), err)
		}
		return reply.Held
	}
	if held := checkpoint(); len(held) != 0 {
		t.Fatalf("the start context repeats what the first message said: %v", held)
	}
	if held := checkpoint(); len(held) != 1 || held[0].ID != open.ID {
		t.Fatalf("a later start, after a compaction, lists %v, want %s", held, open.ID)
	}

	out, refused = startFor(mine.ID, "mine")
	handed := childOf(out)
	got := itemNow(mine.ID)
	last := got.Timeline[len(got.Timeline)-1]
	if refused || handed == "" || got.State != ledger.WorkInProgress || got.Assignee != handed || last.Actor != parentID || !strings.Contains(last.Text, "handed to "+handed) {
		t.Fatalf("start on the lead's own work: refused=%v out=%v item=%+v, want it handed by %s to the new session", refused, out, got, parentID)
	}

	before := len(f.lifecycle.Daemon().Calls("thread/start"))
	out, refused = startFor(theirs.ID, "theirs")
	if !refused || out["code"] != startItemHeldCode || !strings.Contains(fmt.Sprint(out["message"]), "someone-else") {
		t.Fatalf("start on another session's work: refused=%v out=%v, want item_held naming its holder", refused, out)
	}
	if after := len(f.lifecycle.Daemon().Calls("thread/start")); after != before {
		t.Fatalf("a refused start still started %d threads", after-before)
	}
	if got := itemNow(theirs.ID); got.Assignee != "someone-else" {
		t.Fatalf("a refused start moved the item to %s", got.Assignee)
	}

	reviewed := work(ledger.WorkRequest{SessionID: parentID, Action: ledger.WorkAdd, Text: "the lead's work in review"})
	work(ledger.WorkRequest{SessionID: parentID, Action: ledger.WorkClaim, ItemID: reviewed.ID})
	work(ledger.WorkRequest{SessionID: parentID, Action: ledger.WorkSubmit, ItemID: reviewed.ID})
	out, refused = startFor(reviewed.ID, "reviewer")
	if !refused || out["code"] != startItemHeldCode || !strings.Contains(fmt.Sprint(out["message"]), "start its reviewer without item") {
		t.Fatalf("start on the lead's own work in review: refused=%v out=%v, want it told to start the reviewer without item", refused, out)
	}
	if got := itemNow(reviewed.ID); got.State != ledger.WorkInReview || got.Assignee != parentID {
		t.Fatalf("a refused reviewer start moved the item: state=%s assignee=%s", got.State, got.Assignee)
	}
}

func TestALeadHandsItsItemToAWorkerItStartsOnAPairedHost(t *testing.T) {
	laptop, vps, vpsRecord, laptopRecord := pairedBothWays(t)
	moveSession(t, laptop, "laptop-a", widgetRepo(t, "https://github.com/example/widget.git"), time.Now())
	laptop.daemon.discoverCatalog(context.Background())
	store := laptop.daemon.ledgerStore()
	if err := store.Enable(widgetKey, ledger.AttachEachPrompt); err != nil {
		t.Fatal(err)
	}
	added, err := store.Work(ledger.WorkRequest{ProjectKey: widgetKey, SessionID: "laptop-a", Action: ledger.WorkAdd, Text: "add the index"}, time.Now())
	if err != nil {
		t.Fatal(err)
	}
	if _, err := store.Work(ledger.WorkRequest{ProjectKey: widgetKey, SessionID: "laptop-a", Action: ledger.WorkClaim, ItemID: added.Item.ID}, time.Now()); err != nil {
		t.Fatal(err)
	}
	lead := mustMCP(t, laptop, "laptop-a")
	start := map[string]any{"surface": "codex", "host": vpsRecord.Name, "cwd": widgetRepo(t, "https://github.com/example/widget.git"), "message": "build the index", "item": added.Item.ID, "clientRequestId": "elsewhere"}
	if out, refused := callMCP(t, lead, "agenthail_create", start); !refused || !strings.Contains(fmt.Sprint(out["message"]), "point this host's ledger for the project at laptop") {
		t.Fatalf("a worker whose host keeps its own ledger for the project: %v", out)
	}
	testkit.Eventually(t, "the laptop's project reaches the vps", 10*time.Second, func() bool {
		return slices.ContainsFunc(sessionsOf(vps.snapshot(t), laptopRecord.ID), func(row dashboardSession) bool {
			return row.Project != nil && row.Project.ID == widgetKey
		})
	})
	mustLedger(t, vps, "/api/v1/ledger/owner", ledgerOwnerRequest{ProjectKey: widgetKey, Host: "laptop"}, nil)
	out, refused := callMCP(t, lead, "agenthail_create", map[string]any{"surface": "codex", "host": vpsRecord.Name, "cwd": widgetRepo(t, "https://github.com/example/widget.git"), "message": "build the index", "item": added.Item.ID, "clientRequestId": "hand-over"})
	if refused {
		t.Fatalf("start a worker on %s for %s: %v", vpsRecord.Name, added.Item.ID, out)
	}
	board, err := store.Board(widgetKey)
	if err != nil {
		t.Fatal(err)
	}
	item, _ := board.WorkItem(added.Item.ID)
	last := item.Timeline[len(item.Timeline)-1]
	if item.State != ledger.WorkInProgress || item.Assignee != "started" || last.Actor != "laptop-a" || !strings.Contains(last.Text, "handed to started") {
		t.Fatalf("the lead's ledger reads %+v, want %s handed by laptop-a to the worker on %s", item, added.Item.ID, vpsRecord.Name)
	}
	starts := vps.fake.startOptions
	if len(starts) != 1 || !strings.Contains(starts[0].Message, "You hold "+added.Item.ID) || !strings.HasSuffix(starts[0].Message, "build the index") {
		t.Fatalf("the worker's first message: %+v", starts)
	}
}
