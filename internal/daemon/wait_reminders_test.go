package daemon

import (
	"fmt"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
)

func waitOn(words string) map[string]any {
	return map[string]any{"headline": "Holding", "waitingOn": words}
}

// nudgeWorker hands the worker a message from someone other than its hearer, as a pull request's notice is, so it runs
// a turn its hearer did not start.
func (f *mcpAnswerFixture) nudgeWorker(t *testing.T, key, message string) {
	t.Helper()
	if _, err := f.r.QueueMessageWithOptions("worker", message, key, surface.SendOptions{SourceSessionID: surface.SystemSessionID}); err != nil {
		t.Fatal(err)
	}
	worker := f.surface.sessions["worker"]
	f.d.drainMessageQueue(t.Context(), f.surface, &worker)
}

// The zchess workers waited on their lead's word that a long run was done, and woke and reworded the same wait every
// turn: "the ladder run is done", "the ladder run and its replay are done", "forge is yours".
func TestAWorkerThatRewordsItsWaitEveryTurnRaisesOneNoticeAndRemindersOnlyOnTheSchedule(t *testing.T) {
	f, pushes := leadWaitFixture(t)
	words := []string{"the ladder run is done", "the ladder run and its replay are done", "forge is yours"}
	workerTurn(t, f, f.worker, "turn-1", waitOn(words[0]))
	f.sweepLeadWaits(t, 0)
	for i, said := range words[1:] {
		f.nudgeWorker(t, fmt.Sprint("nudge-", i), "[agenthail] A channel post you were named in.")
		workerTurn(t, f, f.worker, fmt.Sprint("turn-", i+2), waitOn(said))
		f.sweepLeadWaits(t, 0)
	}
	queued := f.queuedWaitNotices(t, "lead")
	if len(queued) != 1 || !strings.HasPrefix(queued[0], "pending: ") || !strings.Contains(queued[0], "waiting on you: the ladder run is done") {
		t.Fatalf("a wait reworded every turn raised %d notices: %q", len(queued), queued)
	}
	if row := f.row(t, "worker"); row.TurnState == nil || !row.TurnState.Parked {
		t.Fatalf("the reworded wait does not read as carried on: %+v", row.TurnState)
	}

	f.sweepLeadWaits(t, 4*time.Minute)
	if queued := f.queuedWaitNotices(t, "lead"); len(queued) != 1 {
		t.Fatalf("the hearer was reminded before the first step: %q", queued)
	}
	f.sweepLeadWaits(t, 6*time.Minute)
	standing := f.waitNotices(t, "lead")
	if len(standing) != 1 || !strings.Contains(standing[0], "still waiting on you: forge is yours") || !strings.Contains(standing[0], `"requestId":"turn:turn-3"`) {
		t.Fatalf("the reminder does not take the newest wording and turn: %q", standing)
	}
	if len(waitingTurns(f.sweepLeadWaits(t, 6*time.Minute))) != 0 || pushes.count(turnNeedsYouEvent) != 0 {
		t.Fatal("the reworded wait reached the person early")
	}
}

func TestAHearersAnswerKeepsTheScheduleWideningFromTheAnswerAndTheWaitReachesThePersonTwoHoursAfterIt(t *testing.T) {
	f, pushes := leadWaitFixture(t)
	workerTurn(t, f, f.worker, "turn-1", waitOn("the ladder run is done"))
	f.sweepLeadWaits(t, 0)

	f.deliverToWorker(t, f.lead, "Not yet, the replay is still running")
	workerTurn(t, f, f.worker, "turn-2", waitOn("the replay is done and forge is free"))
	f.sweepLeadWaits(t, 0)
	if standing := f.waitNotices(t, "lead"); len(standing) != 0 {
		t.Fatalf("the hearer that just answered still has a notice, or was told again: %q", standing)
	}
	for _, after := range []time.Duration{6 * time.Minute, 14 * time.Minute} {
		f.sweepLeadWaits(t, after)
		if standing := f.waitNotices(t, "lead"); len(standing) != 0 {
			t.Fatalf("the hearer was reminded %s after its answer, before the step it reached: %q", after, standing)
		}
	}
	f.sweepLeadWaits(t, 16*time.Minute)
	standing := f.waitNotices(t, "lead")
	if len(standing) != 1 || !strings.Contains(standing[0], "still waiting on you: the replay is done and forge is free") {
		t.Fatalf("the hearer was not reminded 15 minutes after its answer: %q", standing)
	}

	if page := f.sweepLeadWaits(t, 119*time.Minute); len(waitingTurns(page)) != 0 || pushes.count(turnNeedsYouEvent) != 0 {
		t.Fatalf("the wait reached the person before two hours from the answer: %+v", page)
	}
	page := f.sweepLeadWaits(t, 121*time.Minute)
	if turns := waitingTurns(page); len(turns) != 1 || !strings.Contains(turns[0].Reason, "has not answered in 2 hours") || pushes.count(turnNeedsYouEvent) != 1 {
		t.Fatalf("a wait unanswered two hours after the answer did not reach the person: %+v, %d pushes", page, pushes.count(turnNeedsYouEvent))
	}
}

func (f *mcpAnswerFixture) snooze(t *testing.T, request map[string]any) {
	t.Helper()
	request["sessionId"], request["decision"] = "worker", "snooze"
	if out, refused := callMCP(t, f.lead, "agenthail_answer", request); refused {
		t.Fatalf("the snooze was refused: %v", out)
	}
}

func TestASnoozedWaitIsSilentUntilTheSnoozeEndsThenRemindsAtOnceAndReachesThePersonTwoHoursLater(t *testing.T) {
	f, pushes := leadWaitFixture(t)
	workerTurn(t, f, f.worker, "turn-1", waitOn("forge is yours"))
	f.sweepLeadWaits(t, 0)

	for _, bad := range []map[string]any{{"minutes": 2}, {"minutes": 2000}, {"minutes": 30, "until": map[string]any{"kind": "condition", "target": "forge free"}}} {
		bad["requestId"], bad["sessionId"], bad["decision"] = "turn:turn-1", "worker", "snooze"
		if code := refusalCode(t, f.lead, "agenthail_answer", bad); code == "" {
			t.Fatalf("the snooze %v was taken", bad)
		}
	}
	if code := refusalCode(t, f.worker, "agenthail_answer", map[string]any{"requestId": "turn:turn-1", "sessionId": "worker", "decision": "snooze"}); code == "" {
		t.Fatal("a session that is not the wait's hearer snoozed it")
	}
	f.snooze(t, map[string]any{"requestId": "turn:turn-1", "minutes": 180})
	if standing := f.waitNotices(t, "lead"); len(standing) != 0 {
		t.Fatalf("the snooze left the notice standing: %q", standing)
	}
	for _, after := range []time.Duration{6 * time.Minute, 60 * time.Minute, 150 * time.Minute, 179 * time.Minute} {
		page := f.sweepLeadWaits(t, after)
		if standing := f.waitNotices(t, "lead"); len(standing) != 0 || len(waitingTurns(page)) != 0 || pushes.count(turnNeedsYouEvent) != 0 {
			t.Fatalf("%s into a three-hour snooze the hearer was reminded or the person told: %q %+v", after, standing, page)
		}
	}

	f.sweepLeadWaits(t, 181*time.Minute)
	standing := f.waitNotices(t, "lead")
	if len(standing) != 1 || !strings.HasPrefix(standing[0], "[agenthail] Reminder: ") {
		t.Fatalf("the hearer was not reminded when its snooze ended: %q", standing)
	}
	told := len(f.queuedWaitNotices(t, "lead"))
	f.sweepLeadWaits(t, 185*time.Minute)
	if len(f.queuedWaitNotices(t, "lead")) != told {
		t.Fatal("the hearer was reminded before the schedule's first step after its snooze")
	}
	f.sweepLeadWaits(t, 187*time.Minute)
	if len(f.queuedWaitNotices(t, "lead")) != told+1 {
		t.Fatal("the schedule did not start over from the snooze's end")
	}
	if page := f.sweepLeadWaits(t, 299*time.Minute); len(waitingTurns(page)) != 0 {
		t.Fatalf("the wait reached the person before two hours from its snooze's end: %+v", page)
	}
	if page := f.sweepLeadWaits(t, 302*time.Minute); len(waitingTurns(page)) != 1 || pushes.count(turnNeedsYouEvent) != 1 {
		t.Fatalf("a wait unanswered two hours after its snooze ended did not reach the person: %+v", page)
	}
}

func TestAWaitSnoozedWithNoTimeIsTheHearersToAnswerForAnHour(t *testing.T) {
	f, _ := leadWaitFixture(t)
	workerTurn(t, f, f.worker, "turn-1", waitOn("forge is yours"))
	f.sweepLeadWaits(t, 0)
	f.snooze(t, map[string]any{"requestId": "turn:turn-1"})
	f.sweepLeadWaits(t, 59*time.Minute)
	if standing := f.waitNotices(t, "lead"); len(standing) != 0 {
		t.Fatalf("the hearer that said it will answer was reminded within the hour: %q", standing)
	}
	f.sweepLeadWaits(t, 61*time.Minute)
	if standing := f.waitNotices(t, "lead"); len(standing) != 1 {
		t.Fatalf("the hearer was not reminded after the hour: %q", standing)
	}
}

func (f *mcpAnswerFixture) workerMessages(t *testing.T) []string {
	t.Helper()
	rows, err := f.r.ListQueue(true, nil)
	if err != nil {
		t.Fatal(err)
	}
	var messages []string
	for _, row := range rows {
		if row.SessionID == "worker" && row.SourceSessionID == surface.SystemSessionID {
			messages = append(messages, row.Message)
		}
	}
	return messages
}

// @zchess-tests waited with until on its lead's turn for the lead's word, woke on every turn the lead ended, and gave up.
func TestAWaitOnANamedConditionWakesTheWorkerOnceItsLeadSignalsItWithNoNoticeToTheLead(t *testing.T) {
	f, pushes := leadWaitFixture(t)
	workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "Holding", "until": map[string]any{"kind": "condition", "target": "Forge  Free"}})
	f.sweepLeadWaits(t, 0)
	f.open(t, "lead", "lead-prompt")
	endTurnAs(t, f, f.lead, "lead", "lead-1", map[string]any{"headline": "Started the ladder replay"})
	f.d.sweepEventWaits(time.Now())
	page := f.sweepLeadWaits(t, beforeThePerson)
	if queued := f.queuedWaitNotices(t, "lead"); len(queued) != 0 || len(waitingTurns(page)) != 0 || pushes.count(turnNeedsYouEvent) != 0 {
		t.Fatalf("a wait on a condition reached the lead or the person: %q %+v", queued, page)
	}
	if woke := f.workerMessages(t); len(woke) != 0 {
		t.Fatalf("the worker woke before the condition was signaled: %q", woke)
	}

	out, refused := callMCP(t, f.lead, "agenthail_send", map[string]any{"condition": "forge free", "message": "The ladder replay is done; forge is yours."})
	if refused || !strings.Contains(fmt.Sprint(out), "woke 1 waiting") {
		t.Fatalf("the signal: %v", out)
	}
	woke := f.workerMessages(t)
	if len(woke) != 1 || !strings.Contains(woke[0], `signaled "forge free"`) || !strings.Contains(woke[0], "The ladder replay is done; forge is yours.") {
		t.Fatalf("the worker was not woken once with the signal: %q", woke)
	}
	f.d.sweepEventWaits(time.Now())
	if again := f.workerMessages(t); len(again) != 1 {
		t.Fatalf("the signal woke the worker again: %q", again)
	}

	workerTurn(t, f, f.worker, "turn-2", map[string]any{"headline": "Holding for the next run", "until": map[string]any{"kind": "condition", "target": "forge free"}})
	f.d.sweepEventWaits(time.Now())
	if again := f.workerMessages(t); len(again) != 1 {
		t.Fatalf("the signal that woke the worker woke its next wait on the condition too: %q", again)
	}
}

func TestAWaitOnAConditionSignaledSinceTheWorkersLastTurnIsRefusedWithTheSignal(t *testing.T) {
	f, _ := leadWaitFixture(t)
	workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "Building"})
	if out, refused := callMCP(t, f.lead, "agenthail_send", map[string]any{"condition": "forge free", "message": "forge is yours"}); refused {
		t.Fatalf("the signal: %v", out)
	}
	out, refused := callMCP(t, f.worker, "agenthail_end_turn", map[string]any{"headline": "Holding", "until": map[string]any{"kind": "condition", "target": "forge free"}})
	if !refused || !strings.Contains(fmt.Sprint(out), "forge is yours") {
		t.Fatalf("a wait on a condition the worker missed was taken: %v", out)
	}
}

func TestASnoozeUntilAConditionEndsWhenItIsSignaled(t *testing.T) {
	f, _ := leadWaitFixture(t)
	workerTurn(t, f, f.worker, "turn-1", waitOn("forge is yours"))
	f.sweepLeadWaits(t, 0)
	f.snooze(t, map[string]any{"requestId": "turn:turn-1", "until": map[string]any{"kind": "condition", "target": "forge free"}})
	f.sweepLeadWaits(t, beforeThePerson)
	if standing := f.waitNotices(t, "lead"); len(standing) != 0 {
		t.Fatalf("the hearer was reminded before the condition it snoozed until: %q", standing)
	}
	if out, refused := callMCP(t, f.lead, "agenthail_send", map[string]any{"condition": "forge free", "message": "forge is free"}); refused {
		t.Fatalf("the signal: %v", out)
	}
	f.sweepLeadWaits(t, beforeThePerson)
	if standing := f.waitNotices(t, "lead"); len(standing) != 1 || !strings.HasPrefix(standing[0], "[agenthail] Reminder: ") {
		t.Fatalf("the hearer was not reminded once the condition it snoozed until was signaled: %q", standing)
	}
}

// An upgrade finds waits that ended turns long before it, with none of them yet opened by a sweep, as two waits from
// two weeks earlier were on the first build with these reminders.
func TestAWaitFromBeforeTheUpgradeIsToldOnceAndRemindedOnTheScheduleFromThenNotPassedStraightToThePerson(t *testing.T) {
	f, pushes := leadWaitFixture(t)
	workerTurn(t, f, f.worker, "turn-1", waitOn("the pull request is merged"))
	const upgraded = 14 * 24 * time.Hour

	for _, after := range []time.Duration{upgraded, upgraded + time.Minute, upgraded + 4*time.Minute} {
		page := f.sweepLeadWaits(t, after)
		if queued := f.queuedWaitNotices(t, "lead"); len(queued) != 1 || !strings.Contains(queued[0], "is waiting on you: the pull request is merged") {
			t.Fatalf("%s after the wait began, its hearer has the notices %q, want the one first notice", after, queued)
		}
		if turns := waitingTurns(page); len(turns) != 0 || pushes.count(turnNeedsYouEvent) != 0 {
			t.Fatalf("a wait the upgrade found reached the person at once: %+v", turns)
		}
	}
	f.sweepLeadWaits(t, upgraded+6*time.Minute)
	if standing := f.waitNotices(t, "lead"); len(standing) != 1 || !strings.Contains(standing[0], "still waiting on you") {
		t.Fatalf("the hearer was not reminded on the first step after the upgrade: %q", standing)
	}
	if page := f.sweepLeadWaits(t, upgraded+119*time.Minute); len(waitingTurns(page)) != 0 || pushes.count(turnNeedsYouEvent) != 0 {
		t.Fatal("the wait reached the person before two hours from the upgrade")
	}
	if page := f.sweepLeadWaits(t, upgraded+121*time.Minute); len(waitingTurns(page)) != 1 || pushes.count(turnNeedsYouEvent) != 1 {
		t.Fatalf("a wait unanswered two hours after the upgrade did not reach the person: %+v", page)
	}
}
