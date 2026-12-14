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
