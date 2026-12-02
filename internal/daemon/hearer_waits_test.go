package daemon

import (
	"fmt"
	"strings"
	"testing"
	"time"

	"github.com/modelcontextprotocol/go-sdk/mcp"
	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func leadWaitFixture(t *testing.T) (*mcpAnswerFixture, *pushRecorder) {
	t.Helper()
	f := newMCPAnswerFixture(t)
	pushes := newPushRecorder(t, f.r)
	f.lead = f.asProjectLead(t, "lead")
	return f, pushes
}

func (f *mcpAnswerFixture) holdWork(t *testing.T, text string) {
	t.Helper()
	store, key := f.d.ledgerStore(), ledgerKeyAt(t, f.r, f.surface.sessions["worker"].Cwd)
	added, err := store.Work(ledger.WorkRequest{ProjectKey: key, SessionID: "worker", Action: ledger.WorkAdd, Text: text}, time.Now())
	if err != nil {
		t.Fatal(err)
	}
	if _, err := store.Work(ledger.WorkRequest{ProjectKey: key, SessionID: "worker", Action: ledger.WorkClaim, ItemID: added.Item.ID}, time.Now()); err != nil {
		t.Fatal(err)
	}
}

func (f *mcpAnswerFixture) sweepLeadWaits(t *testing.T, after time.Duration) decisionsPage {
	t.Helper()
	f.d.discoverCatalog(t.Context())
	f.d.sweepLeadWaits(t.Context(), time.Now().Add(after))
	f.d.background.wait()
	return freshDecisions(t, f.d)
}

func (f *mcpAnswerFixture) row(t *testing.T, id string) dashboardSession {
	t.Helper()
	f.d.discoverCatalog(t.Context())
	rows, _, err := f.d.decisionRows(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	for _, row := range rows {
		if row.ID == id {
			return row
		}
	}
	t.Fatalf("%s is not among the sessions", id)
	return dashboardSession{}
}

// waitNotices are the notices the daemon queued for a hearer about the worker's waits.
func (f *mcpAnswerFixture) waitNotices(t *testing.T, hearer string) []string {
	t.Helper()
	rows, err := f.r.ListQueue(true, nil)
	if err != nil {
		t.Fatal(err)
	}
	var notices []string
	for _, row := range rows {
		if row.SessionID == hearer && row.SourceSessionID == surface.SystemSessionID && strings.Contains(row.Message, "waiting on you") && row.Status != "canceled" {
			notices = append(notices, row.Message)
		}
	}
	return notices
}

// queuedWaitNotices are every notice the daemon queued for a hearer about the worker's waits, withdrawn ones included,
// as "status: message".
func (f *mcpAnswerFixture) queuedWaitNotices(t *testing.T, hearer string) []string {
	t.Helper()
	rows, err := f.r.ListQueue(true, nil)
	if err != nil {
		t.Fatal(err)
	}
	var notices []string
	for _, row := range rows {
		if row.SessionID == hearer && row.SourceSessionID == surface.SystemSessionID && strings.Contains(row.Message, "waiting on you") {
			notices = append(notices, row.Status+": "+row.Message)
		}
	}
	return notices
}

func TestAWorkersWaitStaysWithTheSessionThatStartedItWhichIsToldAndRemindedOnce(t *testing.T) {
	f, pushes := leadWaitFixture(t)
	workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "Ready", "waitingOn": "Approve the schema change"})

	page := f.sweepLeadWaits(t, 0)
	if len(waitingTurns(page)) != 0 || len(page.LeadHandling) != 1 || page.LeadHandling[0].HeldBy != "lead" || pushes.count(turnNeedsYouEvent) != 0 {
		t.Fatalf("the wait is not held by the session that started the worker: %+v, %d pushes", page, pushes.count(turnNeedsYouEvent))
	}
	notices := f.waitNotices(t, "lead")
	if len(notices) != 1 {
		t.Fatalf("the hearer was told %d times: %q", len(notices), notices)
	}
	for _, want := range []string{"is waiting on you: Approve the schema change", `agenthail_send {"target":`, `"requestId":"turn:turn-1"`, `"decision":"escalate"`} {
		if !strings.Contains(notices[0], want) {
			t.Fatalf("the notice %q does not say %q", notices[0], want)
		}
	}

	f.sweepLeadWaits(t, 11*time.Minute)
	page = f.sweepLeadWaits(t, 3*time.Hour)
	if len(waitingTurns(page)) != 0 || len(page.LeadHandling) != 1 || pushes.count(turnNeedsYouEvent) != 0 {
		t.Fatalf("a wait its hearer can act on reached the person on a timer: %+v, %d pushes", page, pushes.count(turnNeedsYouEvent))
	}
	notices = f.waitNotices(t, "lead")
	if len(notices) != 2 || !strings.HasPrefix(notices[1], "[agenthail] Reminder: ") {
		t.Fatalf("the hearer was not reminded exactly once: %q", notices)
	}
}

func TestAHearerPassesAWaitToThePersonWithItsReasonAndTheWorkersNextTurnClearsIt(t *testing.T) {
	f, pushes := leadWaitFixture(t)
	workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "Ready", "waitingOn": "Approve the schema change"})
	f.sweepLeadWaits(t, 0)

	request := map[string]any{"requestId": "turn:turn-1", "sessionId": "worker", "decision": "escalate"}
	if code := refusalCode(t, f.lead, "agenthail_answer", request); code == "" {
		t.Fatal("a wait was passed on without a reason")
	}
	request["message"] = "it changes billing"
	if code := refusalCode(t, f.worker, "agenthail_answer", request); code == "" {
		t.Fatal("a session that does not hear the wait passed it on")
	}
	if out, refused := callMCP(t, f.lead, "agenthail_answer", request); refused {
		t.Fatalf("the hearer could not pass the wait on: %v", out)
	}
	f.d.background.wait()

	page := freshDecisions(t, f.d)
	reason := "Approve the schema change (@captain: it changes billing)"
	if turns := waitingTurns(page); len(turns) != 1 || len(page.LeadHandling) != 0 || turns[0].Reason != reason || turns[0].Key != "turn:worker:turn-1" {
		t.Fatalf("the passed-on wait is not the person's with its reason: %+v", page)
	}
	if push := pushes.all(turnNeedsYouEvent); len(push) != 1 || push[0]["message"] != "Needs you: "+reason {
		t.Fatalf("the passed-on wait pushed %+v", push)
	}
	if notices := f.waitNotices(t, "lead"); len(notices) != 0 {
		t.Fatalf("the hearer's notice was not withdrawn once it passed the wait on: %q", notices)
	}
	if code := refusalCode(t, f.lead, "agenthail_answer", request); code == "" {
		t.Fatal("a wait was passed on twice")
	}
	if page := f.sweepLeadWaits(t, 0); len(waitingTurns(page)) != 1 || len(page.LeadHandling) != 0 {
		t.Fatalf("a wait its hearer passed on went back to it: %+v", page)
	}

	workerTurn(t, f, f.worker, "turn-2", map[string]any{"headline": "Done"})
	if page := freshDecisions(t, f.d); len(waitingTurns(page)) != 0 || len(page.LeadHandling) != 0 {
		t.Fatalf("the worker's next turn did not clear its wait: %+v", page)
	}
}

func TestAWaitMovesAtOnceWhenItsHearerIsGoneAndPushesOnce(t *testing.T) {
	f, pushes := leadWaitFixture(t)
	workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "Ready", "waitingOn": "Approve the schema change", "waitingFor": "person"})
	if err := f.r.ArchiveSession("lead", time.Now()); err != nil {
		t.Fatal(err)
	}
	page := f.sweepLeadWaits(t, 0)
	turns := waitingTurns(page)
	if len(turns) != 1 || turns[0].Reason != "Approve the schema change (@captain was archived or removed)" || pushes.count(turnNeedsYouEvent) != 1 {
		t.Fatalf("with its hearer archived the wait did not move and push at once: %+v, %d pushes", page, pushes.count(turnNeedsYouEvent))
	}
	if row := f.row(t, "worker"); row.TurnState == nil || row.TurnState.State != turnWaitingPerson || !row.TurnState.Escalated || !row.TurnState.Pushed {
		t.Fatalf("the worker's row = %+v", row.TurnState)
	}
	f.sweepLeadWaits(t, time.Hour)
	if count := pushes.count(turnNeedsYouEvent); count != 1 {
		t.Fatalf("a moved wait pushed again on a later sweep: %d", count)
	}
}

func TestAWaitStaysWithAHearerThatOnlyEndedAndIsToldOfIt(t *testing.T) {
	f, pushes := leadWaitFixture(t)
	lead := f.surface.sessions["lead"]
	lead.Ended = true
	f.surface.sessions["lead"] = lead
	workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "Ready", "waitingOn": "Approve the schema change", "waitingFor": "lead"})
	for _, after := range []time.Duration{0, 3 * time.Hour} {
		page := f.sweepLeadWaits(t, after)
		if len(waitingTurns(page)) != 0 || len(page.LeadHandling) != 1 || page.LeadHandling[0].HeldBy != "lead" || pushes.count(turnNeedsYouEvent) != 0 {
			t.Fatalf("a wait on a hearer that only ended reached the person: %+v, %d pushes", page, pushes.count(turnNeedsYouEvent))
		}
	}
	if notices := f.waitNotices(t, "lead"); len(notices) != 2 || !strings.Contains(notices[0], "is waiting on you: Approve the schema change") {
		t.Fatalf("the ended hearer was not told and reminded once: %q", notices)
	}
}

func TestAWaitMovedBecauseItsHearerCouldNotHearGoesBackOnceItCanAndItIsToldAgain(t *testing.T) {
	f, pushes := leadWaitFixture(t)
	workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "Ready", "waitingOn": "Approve the schema change"})
	f.sweepLeadWaits(t, 0)
	if notices := f.waitNotices(t, "lead"); len(notices) != 1 {
		t.Fatalf("the hearer was told %d times: %q", len(notices), notices)
	}
	if err := f.r.ArchiveSession("lead", time.Now()); err != nil {
		t.Fatal(err)
	}
	page := f.sweepLeadWaits(t, 0)
	if turns := waitingTurns(page); len(turns) != 1 || turns[0].Reason != "Approve the schema change (@captain was archived or removed)" || pushes.count(turnNeedsYouEvent) != 1 {
		t.Fatalf("with its hearer archived the wait did not move: %+v, %d pushes", page, pushes.count(turnNeedsYouEvent))
	}
	if notices := f.waitNotices(t, "lead"); len(notices) != 0 {
		t.Fatalf("the archived hearer's notice was not withdrawn: %q", notices)
	}

	if _, err := f.r.UnarchiveSession("lead"); err != nil {
		t.Fatal(err)
	}
	f.sweepLeadWaits(t, 0)
	page = f.sweepLeadWaits(t, 0)
	if len(waitingTurns(page)) != 0 || len(page.LeadHandling) != 1 || page.LeadHandling[0].HeldBy != "lead" {
		t.Fatalf("the wait did not go back to its hearer once it could hear again: %+v", page)
	}
	if row := f.row(t, "worker"); row.TurnState == nil || !row.TurnState.OnLead || row.TurnState.Escalated {
		t.Fatalf("the worker's row = %+v", row.TurnState)
	}
	if notices := f.waitNotices(t, "lead"); len(notices) != 1 || !strings.Contains(notices[0], "is waiting on you: Approve the schema change") {
		t.Fatalf("the hearer whose notice was withdrawn was not told again: %q", notices)
	}
	if count := pushes.count(turnNeedsYouEvent); count != 1 {
		t.Fatalf("the returned wait pushed again: %d", count)
	}
}

func TestAnIdleCompactionOfAWaitingWorkerLeavesItsWaitAlone(t *testing.T) {
	f, pushes := leadWaitFixture(t)
	workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "Ready", "waitingOn": "Approve the schema change"})
	before := f.sweepLeadWaits(t, 0)
	if len(before.LeadHandling) != 1 {
		t.Fatalf("the wait is not with its hearer: %+v", before)
	}
	if _, err := f.r.QueueIdleCompaction("worker", time.Now()); err != nil {
		t.Fatal(err)
	}
	worker := f.surface.sessions["worker"]
	for _, observation := range []*surface.TurnObservation{
		{Status: surface.StatusBusy, ActiveTurnID: "compact", CompletedTurnID: "turn-1", Reply: &surface.ReplyResult{Text: "reply", Done: true}},
		{Status: surface.StatusIdle, CompletedTurnID: "turn-1", Reply: &surface.ReplyResult{Text: "reply", Done: true}},
	} {
		f.surface.observations["worker"] = observation
		f.d.observeSession(t.Context(), f.surface, &worker)
	}
	f.d.background.wait()
	after := f.sweepLeadWaits(t, 0)
	if len(waitingTurns(after)) != 0 || len(after.LeadHandling) != 1 || after.LeadHandling[0].Since != before.LeadHandling[0].Since || pushes.count(turnNeedsYouEvent) != 0 {
		t.Fatalf("an idle compaction changed the wait: before %+v, after %+v, %d pushes", before, after, pushes.count(turnNeedsYouEvent))
	}
	if notices := f.waitNotices(t, "lead"); len(notices) != 1 {
		t.Fatalf("an idle compaction told the hearer again: %q", notices)
	}
}

func TestAJudgedWaitStaysWithItsHearerUntilItCannotAct(t *testing.T) {
	f, pushes := leadWaitFixture(t)
	replyTurnAs(t, f, "worker", "turn-1")
	if err := f.r.RecordTurnJudgment(registry.TurnJudgment{SessionID: "worker", TurnID: "turn-1", EndedAt: time.Now(), State: turnWaitingPerson, Needs: 0.9, Ending: "Sent the plan for an ack"}); err != nil {
		t.Fatal(err)
	}
	f.d.background.wait()
	if row := f.row(t, "worker"); row.TurnState == nil || row.TurnState.State != turnWaitingWork || !row.TurnState.OnLead {
		t.Fatalf("the judged wait of a worker is not on its hearer: %+v", row.TurnState)
	}
	if page := f.sweepLeadWaits(t, 3*time.Hour); len(waitingTurns(page)) != 0 || pushes.count(turnNeedsYouEvent) != 0 {
		t.Fatalf("a judged wait its hearer can act on moved on a timer: %+v", page)
	}
	if notices := f.waitNotices(t, "lead"); len(notices) != 2 || !strings.Contains(notices[0], "is waiting on you: Sent the plan for an ack") {
		t.Fatalf("the hearer of a judged wait was not told and reminded once: %q", notices)
	}

	if err := f.r.ArchiveSession("lead", time.Now()); err != nil {
		t.Fatal(err)
	}
	page := f.sweepLeadWaits(t, 3*time.Hour)
	reason := "@captain was archived or removed: Sent the plan for an ack"
	if turns := waitingTurns(page); len(turns) != 1 || turns[0].Reason != reason || turns[0].Key != "turn:worker:turn-1" {
		t.Fatalf("with its hearer gone the judged wait is not the person's: %+v", page)
	}
	if push := pushes.all(turnNeedsYouEvent); len(push) != 1 || push[0]["message"] != "Needs you: "+reason {
		t.Fatalf("the moved judged wait pushed %+v", push)
	}
}

func TestAWorkerAwaitingItsHearerIsNotNoticedAgainAndMovesOnlyWhenItCannotAct(t *testing.T) {
	f, pushes := leadWaitFixture(t)
	workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "Asked the lead for an ack"})
	if err := f.r.RecordTurnJudgment(registry.TurnJudgment{SessionID: "worker", TurnID: "turn-1", EndedAt: time.Now(), State: turnDone, Headline: "Asked the lead for an ack", Facts: registry.TurnFacts{Awaiting: []string{"lead"}, AwaitedRelays: 1}}); err != nil {
		t.Fatal(err)
	}
	if row := f.row(t, "worker"); row.TurnState == nil || row.TurnState.Source != turnSourceFacts || !row.TurnState.OnLead {
		t.Fatalf("a worker awaiting its hearer is not waiting on it: %+v", row.TurnState)
	}
	if page := f.sweepLeadWaits(t, 3*time.Hour); len(waitingTurns(page)) != 0 || len(f.waitNotices(t, "lead")) != 0 {
		t.Fatalf("a worker that already messaged its hearer moved or was noticed: %+v", page)
	}
	if err := f.r.ArchiveSession("lead", time.Now()); err != nil {
		t.Fatal(err)
	}
	page := f.sweepLeadWaits(t, 0)
	if turns := waitingTurns(page); len(turns) != 1 || turns[0].Reason != "@captain was archived or removed: Asked the lead for an ack" || pushes.count(turnNeedsYouEvent) != 1 {
		t.Fatalf("with its hearer gone the wait from the facts is not the person's: %+v", page)
	}
}

func TestTheLedgerGateTellsAWorkerToAskItsHearer(t *testing.T) {
	blocked := []ledger.GateResult{{ProjectKey: "app", Blocked: []string{"c1"}}}
	if notice := gateNotice(blocked, "@captain"); !strings.Contains(notice, "agenthail_ask") || !strings.Contains(notice, "@captain") {
		t.Fatalf("a worker's gate notice does not point it to an ask: %s", notice)
	}
	if notice := gateNotice(blocked, ""); strings.Contains(notice, "agenthail_ask") {
		t.Fatalf("a session without a hearer is told to ask one: %s", notice)
	}
}

func TestAMovedWaitDoesNotPushWhenTheWorkerBecomesTheLeadWhileItIsClaimed(t *testing.T) {
	f, pushes := leadWaitFixture(t)
	workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "Ready", "waitingOn": "Approve the schema change"})
	if err := f.r.ArchiveSession("lead", time.Now()); err != nil {
		t.Fatal(err)
	}
	f.d.turnPushRead = func() {
		f.d.turnPushRead = nil
		person := principal{ID: localDashboardPrincipal, Kind: principalPerson}
		if reply := f.d.doAction(t.Context(), person, dashboardActionRequest{Action: "coordinator-set", SessionID: "worker", Name: "mate", Replace: true}); reply.Status != 200 {
			t.Fatalf("coordinator-set status=%d %s", reply.Status, reply.Body)
		}
	}
	f.sweepLeadWaits(t, 0)
	if count := pushes.count(turnNeedsYouEvent); count != 0 {
		t.Fatalf("a wait that stopped being a moved one while its push was claimed pushed %d times", count)
	}
	if end, found, err := f.r.CompletedTurnEnd("worker", "turn-1"); err != nil || !found || !end.WaitPushed.IsZero() {
		t.Fatalf("the claim was not released: %+v %v %v", end, found, err)
	}
}

func TestAWaitGoesToTheProjectLeadOnceTheSessionThatStartedItIsArchived(t *testing.T) {
	f := newMCPAnswerFixture(t)
	pushes := newPushRecorder(t, f.r)
	boss := f.surface.sessions["lead"]
	boss.ID = "boss"
	if err := f.r.RecordObservedSession(boss); err != nil {
		t.Fatal(err)
	}
	f.surface.sessions["boss"] = boss
	f.asProjectLead(t, "boss")

	workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "Ready", "waitingOn": "Approve the schema change", "waitingFor": "person"})
	if err := f.r.ArchiveSession("lead", time.Now()); err != nil {
		t.Fatal(err)
	}
	page := f.sweepLeadWaits(t, 0)
	if len(waitingTurns(page)) != 0 || pushes.count(turnNeedsYouEvent) != 0 {
		t.Fatalf("with the project lead able to act, the wait reached the person: %+v", page)
	}
	held := false
	for _, item := range page.LeadHandling {
		held = held || item.SessionID == "worker" && item.HeldBy == "boss" && item.Role == "lead"
	}
	if !held {
		t.Fatalf("the project lead does not hold the wait: %+v", page.LeadHandling)
	}
	if told, blocked := f.waitNotices(t, "boss"), f.waitNotices(t, "lead"); len(told) != 1 || len(blocked) != 0 {
		t.Fatalf("the project lead was told %q and the archived starter %q", told, blocked)
	}
	if row := f.row(t, "worker"); row.TurnState == nil || !row.TurnState.OnLead {
		t.Fatalf("the worker's row does not wait on a hearer: %+v", row.TurnState)
	}
}

func (f *mcpAnswerFixture) deliverToWorker(t *testing.T, from *mcp.ClientSession, message string) {
	t.Helper()
	if out, refused := callMCP(t, from, "agenthail_send", map[string]any{"target": "worker", "message": message}); refused {
		t.Fatalf("send refused: %v", out)
	}
	worker := f.surface.sessions["worker"]
	f.d.drainMessageQueue(t.Context(), f.surface, &worker)
	if err := f.r.OpenTurn("worker", time.Now()); err != nil {
		t.Fatal(err)
	}
	f.surface.observations["worker"] = &surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "turn-2", CompletedTurnID: "turn-1"}
	f.d.observeSession(t.Context(), f.surface, &worker)
	f.d.background.wait()
}

func TestAWaitStopsCountingOnceTheHearersAnswerStartsTheWorkersNextTurn(t *testing.T) {
	for _, tc := range []struct {
		name string
		end  map[string]any
	}{
		{"said", map[string]any{"headline": "Ready", "waitingOn": "Approve the schema change"}},
		{"judged", nil},
	} {
		t.Run(tc.name, func(t *testing.T) {
			f, pushes := leadWaitFixture(t)
			if tc.end != nil {
				workerTurn(t, f, f.worker, "turn-1", tc.end)
			} else {
				replyTurnAs(t, f, "worker", "turn-1")
				if err := f.r.RecordTurnJudgment(registry.TurnJudgment{SessionID: "worker", TurnID: "turn-1", EndedAt: time.Now(), State: turnWaitingPerson, Needs: 0.9, Ending: "Sent the plan for an ack"}); err != nil {
					t.Fatal(err)
				}
			}
			f.sweepLeadWaits(t, 0)
			if row := f.row(t, "worker"); row.TurnState == nil || !row.TurnState.OnLead || len(f.waitNotices(t, "lead")) != 1 {
				t.Fatalf("the hearer was not told of the wait: %+v %q", row.TurnState, f.waitNotices(t, "lead"))
			}

			f.deliverToWorker(t, f.lead, "Approved")

			page := f.sweepLeadWaits(t, 3*time.Hour)
			if len(page.LeadHandling) != 0 || len(waitingTurns(page)) != 0 || pushes.count(turnNeedsYouEvent) != 0 {
				t.Fatalf("the wait still counts while the worker runs its next turn: %+v, %d pushes", page, pushes.count(turnNeedsYouEvent))
			}
			if notices := f.waitNotices(t, "lead"); len(notices) != 0 {
				t.Fatalf("the hearer is still to be told of a wait the worker's next turn cleared: %q", notices)
			}
			if row := f.row(t, "worker"); row.TurnState != nil && row.TurnState.OnLead {
				t.Fatalf("the busy worker's row still waits on its hearer: %+v", row.TurnState)
			}
		})
	}
}

func TestAJudgmentThatLandsAfterTheNextTurnStartedRaisesNoWait(t *testing.T) {
	f, pushes := leadWaitFixture(t)
	workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "Sent the plan for an ack"})
	f.deliverToWorker(t, f.lead, "Approved")
	if err := f.r.RecordTurnJudgment(registry.TurnJudgment{SessionID: "worker", TurnID: "turn-1", EndedAt: time.Now(), State: turnWaitingPerson, Needs: 0.9, Headline: "Sent the plan for an ack"}); err != nil {
		t.Fatal(err)
	}
	f.d.background.wait()
	page := f.sweepLeadWaits(t, 3*time.Hour)
	if len(page.LeadHandling) != 0 || len(waitingTurns(page)) != 0 || pushes.count(turnNeedsYouEvent) != 0 || len(f.waitNotices(t, "lead")) != 0 {
		t.Fatalf("a judgment of a turn already followed by the next one raised a wait: %+v, %d pushes, %q", page, pushes.count(turnNeedsYouEvent), f.waitNotices(t, "lead"))
	}
}

func TestAWaitItsHearerAnsweredIsParkedWhenTheNextTurnEndsTheSameWay(t *testing.T) {
	f, pushes := leadWaitFixture(t)
	wait := map[string]any{"headline": "Ready", "waitingOn": "Merge the flag table PR"}
	workerTurn(t, f, f.worker, "turn-1", wait)
	f.sweepLeadWaits(t, 0)
	f.deliverToWorker(t, f.lead, "No reply needed, I'll ping you when it merges")
	workerTurn(t, f, f.worker, "turn-2", wait)

	f.sweepLeadWaits(t, 0)
	for i := range 2001 {
		if err := f.r.RecordHistory(registry.HistoryEntry{Kind: "delivered", SessionID: "lead", Message: fmt.Sprint("unrelated ", i)}); err != nil {
			t.Fatal(err)
		}
	}
	page := f.sweepLeadWaits(t, 3*time.Hour)
	if len(page.LeadHandling) != 0 || len(waitingTurns(page)) != 0 || pushes.count(turnNeedsYouEvent) != 0 {
		t.Fatalf("an answered wait repeated by the next turn still needs someone: %+v, %d pushes", page, pushes.count(turnNeedsYouEvent))
	}
	if notices := f.waitNotices(t, "lead"); len(notices) != 1 || !strings.Contains(notices[0], `"requestId":"turn:turn-1"`) {
		t.Fatalf("the hearer was told of an answered wait again: %q", notices)
	}
	row := f.row(t, "worker")
	if row.TurnState == nil || !row.TurnState.Parked || row.Display == nil || row.Display.Label != "Parked on @captain" {
		t.Fatalf("the worker does not read as parked: %+v %+v", row.TurnState, row.Display)
	}

	workerTurn(t, f, f.worker, "turn-3", map[string]any{"headline": "Ready", "waitingOn": "Pick the branch name"})
	f.sweepLeadWaits(t, 0)
	if notices := f.waitNotices(t, "lead"); len(notices) != 1 || !strings.Contains(notices[0], "is waiting on you: Pick the branch name") {
		t.Fatalf("a new wait from the same worker was not told: %q", notices)
	}
}

func TestARepeatedWaitItsHearerHasNotAnsweredIsRemindedOnce(t *testing.T) {
	f, _ := leadWaitFixture(t)
	wait := map[string]any{"headline": "Ready", "waitingOn": "Merge the flag table PR"}
	workerTurn(t, f, f.worker, "turn-1", wait)
	f.sweepLeadWaits(t, 0)
	if _, err := f.r.QueueMessageWithOptions("worker", "[agenthail] Pull request #1446: all required checks passed.", "pr:worker:1446", surface.SendOptions{SourceSessionID: surface.SystemSessionID}); err != nil {
		t.Fatal(err)
	}
	worker := f.surface.sessions["worker"]
	f.d.drainMessageQueue(t.Context(), f.surface, &worker)
	workerTurn(t, f, f.worker, "turn-2", wait)
	if row := f.row(t, "worker"); row.TurnState == nil || !row.TurnState.Parked {
		t.Fatalf("the repeated wait is not parked: %+v", row.TurnState)
	}

	f.sweepLeadWaits(t, 11*time.Minute)
	f.sweepLeadWaits(t, 3*time.Hour)
	notices := f.waitNotices(t, "lead")
	if len(notices) != 2 || !strings.HasPrefix(notices[1], "[agenthail] Reminder: ") || !strings.Contains(notices[1], `"requestId":"turn:turn-2"`) {
		t.Fatalf("a repeated wait its hearer never answered was not reminded exactly once: %q", notices)
	}
}

func TestAParkedWaitReachesThePersonOnceItsHearerIsGone(t *testing.T) {
	f, pushes := leadWaitFixture(t)
	wait := map[string]any{"headline": "Ready", "waitingOn": "Merge the flag table PR"}
	workerTurn(t, f, f.worker, "turn-1", wait)
	f.sweepLeadWaits(t, 0)
	f.deliverToWorker(t, f.lead, "I'll ping you")
	workerTurn(t, f, f.worker, "turn-2", wait)
	if err := f.r.ArchiveSession("lead", time.Now()); err != nil {
		t.Fatal(err)
	}
	page := f.sweepLeadWaits(t, 0)
	if turns := waitingTurns(page); len(turns) != 1 || turns[0].Reason != "Merge the flag table PR (@captain was archived or removed)" || turns[0].Key != "turn:worker:turn-2" || pushes.count(turnNeedsYouEvent) != 1 {
		t.Fatalf("a parked wait with its hearer gone did not reach the person: %+v, %d pushes", page, pushes.count(turnNeedsYouEvent))
	}
}

func TestATurnThatEndedWithoutAWaitNeverRaisesItsHearerAndItsAgentIsToldOnlyWhenItAsks(t *testing.T) {
	for _, tc := range []struct {
		name   string
		ending string
		needs  float64
		told   bool
	}{
		{"idle until an event", "I'm still waiting for the lead's message that #1446 has merged.", 0.05, false},
		{"a question in prose", "Should the follow-up go on #1451 or in a PR of its own?", 0.9, true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			f, pushes := leadWaitFixture(t)
			workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "CLI fixes are ready"})
			f.d.recordTurnJudgment(registry.TurnJudgment{SessionID: "worker", TurnID: "turn-1", EndedAt: time.Now(), JudgedAt: time.Now(), State: turnWaitingPerson, Needs: tc.needs, NeedsTail: tc.needs, Ending: tc.ending, Headline: "CLI fixes are ready"})
			f.d.background.wait()
			page := f.sweepLeadWaits(t, 3*time.Hour)
			if notices := f.waitNotices(t, "lead"); len(notices) != 0 {
				t.Fatalf("the hearer was told %q", notices)
			}
			if len(page.LeadHandling) != 0 || len(waitingTurns(page)) != 0 || pushes.count(turnNeedsYouEvent) != 0 {
				t.Fatalf("the turn waits on someone: %+v, %d pushes", page, pushes.count(turnNeedsYouEvent))
			}
			if row := f.row(t, "worker"); row.TurnState == nil || row.TurnState.State != turnDone {
				t.Fatalf("the worker's row = %+v", row.TurnState)
			}
			if told := f.askedNotices(t, "worker"); (len(told) == 1) != tc.told || len(told) > 1 {
				t.Fatalf("the worker was told %q, want told %t", told, tc.told)
			}
		})
	}
}

func TestAParkedWaitAnsweredByOneHearerIsStillRemindedToTheNextOne(t *testing.T) {
	f := newMCPAnswerFixture(t)
	boss := f.surface.sessions["lead"]
	boss.ID = "boss"
	if err := f.r.RecordObservedSession(boss); err != nil {
		t.Fatal(err)
	}
	f.surface.sessions["boss"] = boss
	f.asProjectLead(t, "boss")

	wait := map[string]any{"headline": "Ready", "waitingOn": "Merge the flag table PR"}
	workerTurn(t, f, f.worker, "turn-1", wait)
	f.sweepLeadWaits(t, 0)
	f.deliverToWorker(t, f.lead, "I'll ping you")
	workerTurn(t, f, f.worker, "turn-2", wait)
	f.sweepLeadWaits(t, 0)
	if told := f.waitNotices(t, "lead"); len(told) != 1 {
		t.Fatalf("the starter was told %q", told)
	}

	if err := f.r.ArchiveSession("lead", time.Now()); err != nil {
		t.Fatal(err)
	}
	f.sweepLeadWaits(t, 0)
	f.sweepLeadWaits(t, 11*time.Minute)
	told := f.waitNotices(t, "boss")
	if len(told) != 2 || !strings.HasPrefix(told[1], "[agenthail] Reminder: ") {
		t.Fatalf("the project lead, which never answered, was not told and reminded once: %q", told)
	}
}

var waitSurfaces = []struct {
	kind    surface.SurfaceKind
	runtime surface.RuntimeKind
}{{surface.KindClaude, surface.RuntimeClaudeHost}, {surface.KindCodex, surface.RuntimeCodexAppServer}}

// workerWorksAgain is the worker seen running a turn no prompt of the person started, as one a message taken into its
// run, a background task's notice or Claude itself began: no prompt hook opens it.
func (f *mcpAnswerFixture) workerWorksAgain(t *testing.T, completed, active string) {
	t.Helper()
	worker := f.surface.sessions["worker"]
	f.surface.observations["worker"] = &surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: active, CompletedTurnID: completed, Reply: &surface.ReplyResult{Text: "reply", Done: true}, Activity: &surface.Activity{BusySince: time.Now()}}
	f.d.observeSession(t.Context(), f.surface, &worker)
	f.d.background.wait()
}

// judgedFirstTurn is a worker's first turn ending without end_turn and judged waiting on its hearer: no turn of it was
// ever opened, so nothing but the worker's own state can clear it.
func judgedFirstTurn(t *testing.T, f *mcpAnswerFixture) {
	t.Helper()
	worker := f.surface.sessions["worker"]
	for _, observation := range []*surface.TurnObservation{
		{Status: surface.StatusBusy, ActiveTurnID: "turn-1"},
		{Status: surface.StatusIdle, CompletedTurnID: "turn-1", Reply: &surface.ReplyResult{Text: "Running the review now", Done: true}},
	} {
		f.surface.observations["worker"] = observation
		f.d.observeSession(t.Context(), f.surface, &worker)
	}
	if err := f.r.RecordTurnJudgment(registry.TurnJudgment{SessionID: "worker", TurnID: "turn-1", EndedAt: time.Now(), State: turnWaitingPerson, Needs: 0.9, Ending: "Running the review now. Should I also report the timing?"}); err != nil {
		t.Fatal(err)
	}
	f.d.background.wait()
}

func TestAWorkersWaitClearsOnceItWorksAgainAndItsHearerIsNotReminded(t *testing.T) {
	for _, on := range waitSurfaces {
		for _, waited := range []struct {
			name string
			wait func(*testing.T, *mcpAnswerFixture)
			// said is a wait the worker's next turn can carry on by ending the same way.
			said bool
		}{
			{"said with end_turn", func(t *testing.T, f *mcpAnswerFixture) {
				workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "Ready", "waitingOn": "Approve the schema change"})
			}, true},
			{"judged on a first turn", judgedFirstTurn, false},
		} {
			for _, again := range []struct {
				name  string
				works func(*testing.T, *mcpAnswerFixture)
				// sendable is a surface the fixture delivers to; its Codex threads are read only.
				sendable bool
				answers  bool
			}{
				{"seen working", func(t *testing.T, f *mcpAnswerFixture) { f.workerWorksAgain(t, "turn-1", "turn-2") }, false, false},
				{"handed a message", func(t *testing.T, f *mcpAnswerFixture) {
					if out, refused := callMCP(t, f.lead, "agenthail_send", map[string]any{"target": "worker", "message": "Approved"}); refused {
						t.Fatalf("send refused: %v", out)
					}
					worker := f.surface.sessions["worker"]
					f.d.drainMessageQueue(t.Context(), f.surface, &worker)
					f.d.background.wait()
				}, true, true},
			} {
				if again.sendable && on.kind != surface.KindClaude {
					continue
				}
				t.Run(string(on.kind)+"/"+waited.name+"/"+again.name, func(t *testing.T) {
					f := newMCPAnswerFixtureOn(t, on.kind, on.runtime)
					pushes := newPushRecorder(t, f.r)
					f.lead = f.asProjectLead(t, "lead")
					waited.wait(t, f)
					if row := f.row(t, "worker"); row.TurnState == nil || !row.TurnState.OnLead {
						t.Fatalf("the worker is not waiting on its hearer: %+v", row.TurnState)
					}
					f.d.sweepLeadWaits(t.Context(), time.Now())
					f.d.background.wait()
					if notices := f.waitNotices(t, "lead"); len(notices) != 1 {
						t.Fatalf("the hearer was not told of the wait once: %q", notices)
					}

					again.works(t, f)
					if row := f.row(t, "worker"); row.TurnState != nil {
						t.Fatalf("a worker that works again still shows its wait: %+v", row.TurnState)
					}
					f.d.sweepLeadWaits(t.Context(), time.Now())
					if waited.said && !again.answers {
						if notices := f.waitNotices(t, "lead"); len(notices) != 1 {
							t.Fatalf("the notice of a wait the running turn may carry on was withdrawn: %q", notices)
						}
						workerTurn(t, f, f.worker, "turn-2", map[string]any{"headline": "Schema change merged"})
						f.d.sweepLeadWaits(t.Context(), time.Now())
					}
					if notices := f.waitNotices(t, "lead"); len(notices) != 0 {
						t.Fatalf("the notice of a wait that no longer stands was not withdrawn: %q", notices)
					}
					page := f.sweepLeadWaits(t, 3*time.Hour)
					if len(page.LeadHandling) != 0 || len(waitingTurns(page)) != 0 || pushes.count(turnNeedsYouEvent) != 0 || len(f.waitNotices(t, "lead")) != 0 {
						t.Fatalf("a worker that works again is still waiting or its hearer was reminded: %+v, notices %q", page, f.waitNotices(t, "lead"))
					}
				})
			}
		}
	}
}

func TestATurnJudgedAfterTheWorkerWorksAgainOpensNoWait(t *testing.T) {
	for _, on := range waitSurfaces {
		t.Run(string(on.kind), func(t *testing.T) {
			f := newMCPAnswerFixtureOn(t, on.kind, on.runtime)
			pushes := newPushRecorder(t, f.r)
			f.lead = f.asProjectLead(t, "lead")
			workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "Running the review now"})
			f.workerWorksAgain(t, "turn-1", "turn-2")
			if err := f.r.RecordTurnJudgment(registry.TurnJudgment{SessionID: "worker", TurnID: "turn-1", EndedAt: time.Now(), State: turnWaitingPerson, Needs: 0.9, Headline: "Running the review now"}); err != nil {
				t.Fatal(err)
			}
			if row := f.row(t, "worker"); row.TurnState != nil {
				t.Fatalf("a judgment of the turn before the one the worker runs shows a wait: %+v", row.TurnState)
			}
			page := f.sweepLeadWaits(t, 3*time.Hour)
			if len(page.LeadHandling) != 0 || len(waitingTurns(page)) != 0 || pushes.count(turnNeedsYouEvent) != 0 || len(f.waitNotices(t, "lead")) != 0 {
				t.Fatalf("a busy worker's judged turn opened a wait: %+v, notices %q", page, f.waitNotices(t, "lead"))
			}
		})
	}
}

func TestAWaitALaterTurnEndedStaysEndedWhenThatTurnIsInterrupted(t *testing.T) {
	for _, on := range waitSurfaces {
		for _, waited := range []struct {
			name string
			wait func(*testing.T, *mcpAnswerFixture)
		}{
			{"said with end_turn", func(t *testing.T, f *mcpAnswerFixture) {
				workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "Ready", "waitingOn": "Approve the schema change"})
			}},
			{"judged on a first turn", judgedFirstTurn},
		} {
			t.Run(string(on.kind)+"/"+waited.name, func(t *testing.T) {
				f := newMCPAnswerFixtureOn(t, on.kind, on.runtime)
				pushes := newPushRecorder(t, f.r)
				f.lead = f.asProjectLead(t, "lead")
				waited.wait(t, f)
				f.d.sweepLeadWaits(t.Context(), time.Now())
				f.workerWorksAgain(t, "turn-1", "turn-2")
				f.d.sweepLeadWaits(t.Context(), time.Now())

				worker := f.surface.sessions["worker"]
				f.surface.observations["worker"] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "turn-1", TerminalTurnID: "turn-2", TerminalError: "turn interrupted", TerminalAt: time.Now(), Reply: &surface.ReplyResult{Text: "reply", Done: true}}
				f.d.observeSession(t.Context(), f.surface, &worker)
				f.d.background.wait()
				if row := f.row(t, "worker"); row.TurnState != nil {
					t.Fatalf("an interrupted later turn brought back the wait it ended: %+v", row.TurnState)
				}
				passOn := map[string]any{"requestId": "turn:turn-1", "sessionId": "worker", "decision": "escalate", "message": "it changes billing"}
				if code := refusalCode(t, f.lead, "agenthail_answer", passOn); code == "" {
					t.Fatal("the hearer passed on a wait a later turn ended")
				}
				f.d.background.wait()
				page := f.sweepLeadWaits(t, 3*time.Hour)
				if len(page.LeadHandling) != 0 || len(waitingTurns(page)) != 0 || pushes.count(turnNeedsYouEvent) != 0 || len(f.waitNotices(t, "lead")) != 0 {
					t.Fatalf("a wait a later turn ended is waiting again: %+v, notices %q", page, f.waitNotices(t, "lead"))
				}
			})
		}
	}
}

func TestAWaitDoesNotPushWhenTheWorkerRunsALaterTurnWhileItsPushIsClaimed(t *testing.T) {
	for _, tc := range []struct {
		name   string
		wait   func(*testing.T, *mcpAnswerFixture)
		pushed func(*testing.T, *mcpAnswerFixture) bool
	}{
		{"said with end_turn", func(t *testing.T, f *mcpAnswerFixture) {
			workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "Ready", "waitingOn": "Approve the schema change"})
		}, func(t *testing.T, f *mcpAnswerFixture) bool {
			end, found, err := f.r.CompletedTurnEnd("worker", "turn-1")
			if err != nil || !found {
				t.Fatalf("the turn's end is gone: %v %v", found, err)
			}
			return !end.WaitPushed.IsZero()
		}},
		{"judged", judgedFirstTurn, func(t *testing.T, f *mcpAnswerFixture) bool {
			judgments, err := f.r.TurnJudgments("worker", 10)
			if err != nil || len(judgments) == 0 {
				t.Fatalf("the turn's judgment is gone: %+v %v", judgments, err)
			}
			return !judgments[0].PushedAt.IsZero()
		}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			f, pushes := leadWaitFixture(t)
			tc.wait(t, f)
			if err := f.r.ArchiveSession("lead", time.Now()); err != nil {
				t.Fatal(err)
			}
			claimed := false
			f.d.turnPushRead = func() {
				f.d.turnPushRead, claimed = nil, true
				if err := f.r.SaveRuntimeState("worker", surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "turn-2", CompletedTurnID: "turn-1"}); err != nil {
					t.Fatal(err)
				}
			}
			f.sweepLeadWaits(t, 0)
			if !claimed {
				t.Fatal("the wait's push was never claimed")
			}
			if count := pushes.count(turnNeedsYouEvent); count != 0 {
				t.Fatalf("a wait the worker's later turn ended while its push was claimed pushed %d times", count)
			}
			if tc.pushed(t, f) {
				t.Fatal("the claim of a push that was never sent was kept")
			}
		})
	}
}

// restartAfterEveryTurn is a worker whose every turn starts the next, as one held to a goal is: it runs again before its
// hearer has read the wait it ended on, and ends each turn waiting the same way. The sweep runs between each step.
func (f *mcpAnswerFixture) restartAfterEveryTurn(t *testing.T, turns int, end map[string]any) {
	t.Helper()
	for i := 2; i <= turns; i++ {
		f.workerWorksAgain(t, fmt.Sprint("turn-", i-1), fmt.Sprint("turn-", i))
		f.sweepLeadWaits(t, 0)
		workerTurn(t, f, f.worker, fmt.Sprint("turn-", i), end)
		f.sweepLeadWaits(t, 0)
	}
}

func TestAWaitAWorkerCarriesOnThroughTurnsThatStartAtOnceIsToldOnce(t *testing.T) {
	f, _ := leadWaitFixture(t)
	wait := map[string]any{"headline": "Holding", "waitingOn": "Send the notes file's path"}
	workerTurn(t, f, f.worker, "turn-1", wait)
	f.sweepLeadWaits(t, 0)
	f.restartAfterEveryTurn(t, 6, wait)
	if queued := f.queuedWaitNotices(t, "lead"); len(queued) != 1 || !strings.HasPrefix(queued[0], "pending: ") {
		t.Fatalf("one wait carried on by every turn was not told exactly once: %q", queued)
	}

	f.sweepLeadWaits(t, 11*time.Minute)
	queued := f.queuedWaitNotices(t, "lead")
	if len(queued) != 2 || !strings.HasPrefix(queued[0], "pending: ") || !strings.HasPrefix(queued[1], "pending: [agenthail] Reminder: ") {
		t.Fatalf("the carried-on wait was not told and reminded once each: %q", queued)
	}
}

func TestAWaitItsHearerAnsweredIsNotToldAgainThoughEveryLaterTurnCarriesItOn(t *testing.T) {
	f, _ := leadWaitFixture(t)
	wait := map[string]any{"headline": "Holding", "waitingOn": "Send the notes file's path"}
	workerTurn(t, f, f.worker, "turn-1", wait)
	f.sweepLeadWaits(t, 0)
	f.deliverToWorker(t, f.lead, "Looking for it now")
	f.sweepLeadWaits(t, 0)
	if notices := f.waitNotices(t, "lead"); len(notices) != 0 {
		t.Fatalf("the notice of a wait its hearer answered was not withdrawn: %q", notices)
	}
	workerTurn(t, f, f.worker, "turn-2", wait)
	f.sweepLeadWaits(t, 0)
	f.restartAfterEveryTurn(t, 6, wait)
	f.sweepLeadWaits(t, 3*time.Hour)
	if queued := f.queuedWaitNotices(t, "lead"); len(queued) != 1 || !strings.HasPrefix(queued[0], "canceled: ") {
		t.Fatalf("a wait its hearer answered was told again: %q", queued)
	}
}
