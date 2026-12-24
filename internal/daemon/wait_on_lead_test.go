package daemon

import (
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func TestAWaitOnTheLeadStaysWithItWhileItIsBusyOrWaitsOnThePersonUntilItPassesItOn(t *testing.T) {
	f, pushes := leadWaitFixture(t)
	workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "Ready", "waitingOn": "Merge the schema change"})
	if row := f.row(t, "worker"); row.TurnState == nil || row.TurnState.State != turnWaitingWork || row.TurnState.Reason != "@captain" {
		t.Fatalf("a worker's wait with no one named is not on its lead: %+v", row.TurnState)
	}

	f.open(t, "lead", "lead-prompt")
	endTurnAs(t, f, f.lead, "lead", "lead-1", map[string]any{"headline": "Blocked", "waitingOn": "Sign in to the build service"})
	for _, after := range []time.Duration{0, beforeThePerson} {
		page := f.sweepLeadWaits(t, after)
		held := false
		for _, item := range page.LeadHandling {
			held = held || item.SessionID == "worker" && item.HeldBy == "lead"
		}
		for _, turn := range waitingTurns(page) {
			if turn.SessionID == "worker" {
				t.Fatalf("with its lead busy and waiting on the person, the worker's wait on it reached the person: %+v", page)
			}
		}
		if !held {
			t.Fatalf("the busy lead does not hold the wait on it: %+v", page.LeadHandling)
		}
	}
	if pushes.count(turnNeedsYouEvent) != 1 {
		t.Fatalf("pushes: %d, want only the lead's own wait", pushes.count(turnNeedsYouEvent))
	}
	var reminders, stale int
	notices := f.queuedWaitNotices(t, "lead")
	for _, notice := range notices {
		status, message, _ := strings.Cut(notice, ": ")
		reminder := strings.Contains(message, "is still waiting on you: Merge the schema change")
		switch {
		case status == "canceled" || status == "delivered" && !reminder:
		case reminder && status != "dead":
			reminders++
		default:
			stale++
		}
	}
	if reminders != 1 || stale != 0 {
		t.Fatalf("the lead has %d reminders and %d first or failed notices, want one reminder: %q", reminders, stale, notices)
	}

	request := map[string]any{"requestId": "turn:turn-1", "sessionId": "worker", "decision": "escalate", "message": "only you can merge"}
	if out, refused := callMCP(t, f.lead, "agenthail_answer", request); refused {
		t.Fatalf("the lead could not pass the wait on: %v", out)
	}
	f.d.background.wait()
	page := freshDecisions(t, f.d)
	found := false
	for _, turn := range waitingTurns(page) {
		found = found || turn.SessionID == "worker" && turn.Reason == "Merge the schema change (@captain: only you can merge)"
	}
	if !found || pushes.count(turnNeedsYouEvent) != 2 {
		t.Fatalf("the passed-on wait is not the person's: %+v, %d pushes", page, pushes.count(turnNeedsYouEvent))
	}
}

func TestAWaitOnTheLeadReachesThePersonOnlyOnceNoSessionIsLeftToActOnIt(t *testing.T) {
	f, pushes := leadWaitFixture(t)
	workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "Ready", "waitingOn": "Merge the schema change", "waitingFor": "lead"})
	if err := f.r.ArchiveSession("lead", time.Now()); err != nil {
		t.Fatal(err)
	}
	page := f.sweepLeadWaits(t, 0)
	if turns := waitingTurns(page); len(turns) != 1 || turns[0].Reason != "Merge the schema change (@captain was archived or removed)" || pushes.count(turnNeedsYouEvent) != 1 {
		t.Fatalf("with its lead archived the wait did not reach the person saying why: %+v, %d pushes", page, pushes.count(turnNeedsYouEvent))
	}
}

func TestAWaitOnASessionWhoseComputerStopsAnsweringFallsThroughToTheLeadThenThePerson(t *testing.T) {
	f, pushes := leadWaitFixture(t)
	if _, err := f.r.AddHost(registry.PairedHost{ID: "h0123456789ab", Name: "peer", Endpoint: "https://peer.invalid", Address: "100.64.0.2", Token: "synthetic", State: hostStateUnreachable}); err != nil {
		t.Fatal(err)
	}
	mirrorPeerSession(t, f, "h0123456789ab", "devin")
	endWorkerTurnWaitingFor(t, f, "turn-1", "Devin's run on the fix branch", "h0123456789ab::devin")
	window := f.d.askRemindAfter()
	if row := f.row(t, "worker"); row.TurnState == nil || row.TurnState.State != turnWaitingWork || row.TurnState.Reason != "the session it waits on" {
		t.Fatalf("a wait on a named session is not on it: %+v", row.TurnState)
	}

	page := f.sweepLeadWaits(t, window/2)
	if len(waitingTurns(page)) != 0 || len(f.waitNotices(t, "lead")) != 0 || pushes.count(turnNeedsYouEvent) != 0 {
		t.Fatalf("a wait on a session whose computer just stopped answering moved: %+v, lead told %q", page, f.waitNotices(t, "lead"))
	}

	page = f.sweepLeadWaits(t, window+time.Minute)
	if len(waitingTurns(page)) != 0 || pushes.count(turnNeedsYouEvent) != 0 {
		t.Fatalf("the wait skipped the lead and reached the person: %+v", page)
	}
	if notices := f.waitNotices(t, "lead"); len(notices) == 0 || !strings.Contains(notices[0], "is waiting on you: Devin's run on the fix branch") {
		t.Fatalf("after the window the wait did not fall through to the lead: %q", notices)
	}

	if err := f.r.ArchiveSession("lead", time.Now()); err != nil {
		t.Fatal(err)
	}
	page = f.sweepLeadWaits(t, window+time.Minute)
	turns := waitingTurns(page)
	if len(turns) != 1 || !strings.HasPrefix(turns[0].Reason, "Devin's run on the fix branch (the session it waits on is on a computer that has not answered since ") || pushes.count(turnNeedsYouEvent) != 1 {
		t.Fatalf("with no session left to act the wait is not the person's: %+v, %d pushes", page, pushes.count(turnNeedsYouEvent))
	}
}

func TestAWaitOnASessionGoneFromAConnectedComputerFallsThroughToTheLeadAtOnce(t *testing.T) {
	f, pushes := leadWaitFixture(t)
	if _, err := f.r.AddHost(registry.PairedHost{ID: "h0123456789ab", Name: "peer", Endpoint: "https://peer.invalid", Address: "100.64.0.2", Token: "synthetic", State: hostStateConnected}); err != nil {
		t.Fatal(err)
	}
	endWorkerTurnWaitingFor(t, f, "turn-1", "Devin's run on the fix branch", "h0123456789ab::devin")
	page := f.sweepLeadWaits(t, 0)
	if len(waitingTurns(page)) != 0 || pushes.count(turnNeedsYouEvent) != 0 {
		t.Fatalf("the wait skipped the lead and reached the person: %+v", page)
	}
	if notices := f.waitNotices(t, "lead"); len(notices) != 1 || !strings.Contains(notices[0], "is waiting on you: Devin's run on the fix branch") {
		t.Fatalf("a wait on a session its computer no longer lists did not fall through to the lead at once: %q", notices)
	}

	if err := f.r.ArchiveSession("lead", time.Now()); err != nil {
		t.Fatal(err)
	}
	page = f.sweepLeadWaits(t, 0)
	if turns := waitingTurns(page); len(turns) != 1 || turns[0].Reason != "Devin's run on the fix branch (the session it waits on was archived or removed)" {
		t.Fatalf("with no session left to act the wait is not the person's saying why: %+v", page)
	}
}

func mirrorPeerSession(t *testing.T, f *mcpAnswerFixture, hostID, id string) {
	t.Helper()
	mirrorPeerRow(t, f, hostID, id, `{"id":"`+hostID+"::"+id+`"}`)
}

func mirrorPeerRow(t *testing.T, f *mcpAnswerFixture, hostID, id, projection string) {
	t.Helper()
	if _, _, err := f.r.ApplyHostCatalogRow(hostID, registry.HostCatalogRow{Session: surface.Session{ID: id, Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Status: surface.StatusIdle, LastActive: time.Now()}, EntityID: hostID + "::" + id, Projection: []byte(projection), ObservedAt: time.Now().UTC()}); err != nil {
		t.Fatal(err)
	}
}

func TestAWaitOnASessionArchivedOnItsComputerFallsThroughToTheLeadAtOnce(t *testing.T) {
	f, pushes := leadWaitFixture(t)
	if _, err := f.r.AddHost(registry.PairedHost{ID: "h0123456789ab", Name: "peer", Endpoint: "https://peer.invalid", Address: "100.64.0.2", Token: "synthetic", State: hostStateConnected}); err != nil {
		t.Fatal(err)
	}
	mirrorPeerRow(t, f, "h0123456789ab", "devin", `{"id":"h0123456789ab::devin","archived":true}`)
	endWorkerTurnWaitingFor(t, f, "turn-1", "Devin's run on the fix branch", "h0123456789ab::devin")
	page := f.sweepLeadWaits(t, 0)
	if len(waitingTurns(page)) != 0 || pushes.count(turnNeedsYouEvent) != 0 {
		t.Fatalf("the wait skipped the lead and reached the person: %+v", page)
	}
	if notices := f.waitNotices(t, "lead"); len(notices) != 1 || !strings.Contains(notices[0], "is waiting on you: Devin's run on the fix branch") {
		t.Fatalf("a wait on a session its computer archived did not fall through to the lead at once: %q", notices)
	}
}

func endWorkerTurnWaitingFor(t *testing.T, f *mcpAnswerFixture, id, waitingOn, waitingFor string) {
	t.Helper()
	observed := f.surface.sessions["worker"]
	for _, observation := range []*surface.TurnObservation{{Status: surface.StatusIdle}, {Status: surface.StatusBusy, ActiveTurnID: id}} {
		f.surface.observations["worker"] = observation
		f.d.observeSession(t.Context(), f.surface, &observed)
	}
	if _, err := f.r.EndTurn(registry.TurnEnd{SessionID: "worker", Headline: "Ready", Source: registry.TurnSourceTool, WaitingOn: waitingOn, WaitingFor: waitingFor}, id, time.Now()); err != nil {
		t.Fatal(err)
	}
	f.surface.observations["worker"] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: id, Reply: &surface.ReplyResult{Text: "reply", Done: true}}
	f.d.observeSession(t.Context(), f.surface, &observed)
	f.d.background.wait()
}

func TestASessionWithNoLeadWaitsOnThePersonAndCannotNameALead(t *testing.T) {
	for _, lead := range []bool{false, true} {
		f := newMCPAnswerFixture(t)
		pushes := newPushRecorder(t, f.r)
		if lead {
			f.lead = f.asProjectLead(t, "lead")
		}
		observed := f.surface.sessions["lead"]
		for _, observation := range []*surface.TurnObservation{{Status: surface.StatusIdle}, {Status: surface.StatusBusy, ActiveTurnID: "turn-1"}} {
			f.surface.observations["lead"] = observation
			f.d.observeSession(t.Context(), f.surface, &observed)
		}
		for _, refused := range []map[string]any{
			{"headline": "Ready", "waitingOn": "Pick a layout", "waitingFor": "lead"},
			{"headline": "Ready", "waitingFor": "person"},
		} {
			if code := refusalCode(t, f.lead, "agenthail_end_turn", refused); code != "invalid" {
				t.Fatalf("lead=%t: %v was not refused as invalid: %q", lead, refused, code)
			}
		}
		endTurnAs(t, f, f.lead, "lead", "turn-1", map[string]any{"headline": "Ready", "waitingOn": "Pick a layout"})
		page := freshDecisions(t, f.d)
		if turns := waitingTurns(page); len(turns) != 1 || turns[0].SessionID != "lead" || turns[0].Reason != "Pick a layout" || pushes.count(turnNeedsYouEvent) != 1 {
			t.Fatalf("lead=%t: a session with no lead does not wait on the person: %+v, %d pushes", lead, page, pushes.count(turnNeedsYouEvent))
		}
	}
}
