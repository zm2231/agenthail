package daemon

import (
	"fmt"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/daemon/prwatch"
	"github.com/zm2231/agenthail/internal/github"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func eventWaitFixture(t *testing.T) (*mcpAnswerFixture, *pushRecorder, *fakeGitHub) {
	t.Helper()
	f, pushes := leadWaitFixture(t)
	fake := &fakeGitHub{viewer: "agent", prs: map[github.Ref]github.PullRequest{}, releases: map[github.Repo]github.Release{}}
	f.d.github = fake
	return f, pushes, fake
}

func openPR(fake *fakeGitHub, number int) github.Ref {
	ref := github.Ref{Repo: acmeApp, Number: number}
	fake.prs[ref] = github.PullRequest{Ref: ref, URL: ref.URL(), Title: "Add the schema change", State: "open"}
	fake.setStatus(github.Status{Ref: ref, Title: "Add the schema change", State: "open"})
	return ref
}

func (f *mcpAnswerFixture) sweepPRs(t *testing.T, now time.Time) {
	t.Helper()
	if err := f.d.prs.Watch(t.Context(), now); err != nil {
		t.Fatal(err)
	}
}

func eventWakes(t *testing.T, r *registry.Registry, session string) []string {
	t.Helper()
	var wakes []string
	for _, message := range wakesFor(t, r, session) {
		if !strings.Contains(message, "waiting on you") {
			wakes = append(wakes, message)
		}
	}
	return wakes
}

func TestAWorkerWaitingOnAPullRequestIsBlockedOnItInNobodysNeedsYouAndWakesOnceItMerges(t *testing.T) {
	f, pushes, fake := eventWaitFixture(t)
	ref := openPR(fake, 1485)
	workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "The login fix is ready", "until": map[string]any{"kind": "pr", "target": ref.URL()}})

	row := f.row(t, "worker")
	if row.TurnState == nil || turnStateLabel(row.TurnState, time.Now()) != "Waiting for PR #1485" {
		t.Fatalf("the row of a worker waiting on a pull request reads %+v", row.TurnState)
	}
	for _, after := range []time.Duration{0, 3 * time.Hour} {
		page := f.sweepLeadWaits(t, after)
		if turns := waitingTurns(page); len(turns) != 0 || len(page.LeadHandling) != 0 {
			t.Fatalf("a wait on a pull request is someone's to act on: %+v, held %+v", turns, page.LeadHandling)
		}
	}
	if notices := f.waitNotices(t, "lead"); len(notices) != 0 || pushes.count(turnNeedsYouEvent) != 0 {
		t.Fatalf("the lead was told or the person pushed: %q, %d pushes", notices, pushes.count(turnNeedsYouEvent))
	}

	now := time.Now()
	f.sweepPRs(t, now)
	if wakes := eventWakes(t, f.r, "worker"); len(wakes) != 0 {
		t.Fatalf("an open pull request woke its waiter: %q", wakes)
	}
	fake.setStatus(github.Status{Ref: ref, Title: "Add the schema change", State: "merged"})
	f.sweepPRs(t, now.Add(prwatch.SweepEvery))
	f.sweepPRs(t, now.Add(2*prwatch.SweepEvery))
	if wakes := eventWakes(t, f.r, "worker"); len(wakes) != 1 || !strings.Contains(wakes[0], "Pull request #1485 (Add the schema change) was merged.") || !strings.Contains(wakes[0], "\n"+ref.URL()) {
		t.Fatalf("the merge woke the worker with %q, want one wake", wakes)
	}
	if row := f.row(t, "worker"); row.TurnState == nil || row.TurnState.State != turnDone {
		t.Fatalf("the row still waits once the pull request merged: %+v", row.TurnState)
	}
}

func TestAWorkerSleepingUntilATimeIsInNobodysNeedsYouAndWakesOnceAtItsTimeEvenAfterItExited(t *testing.T) {
	f, pushes, _ := eventWaitFixture(t)
	workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "Back once the release is out", "until": map[string]any{"kind": "time", "after": 90}})
	ended := time.Now()

	row := f.row(t, "worker")
	if row.TurnState == nil || row.TurnState.Source != turnSourceSleep || row.TurnState.Until.Sub(ended.Add(90*time.Minute)).Abs() > time.Minute {
		t.Fatalf("the row of a sleeping worker reads %+v", row.TurnState)
	}
	if label := turnStateLabel(row.TurnState, ended); !strings.HasPrefix(label, "Sleeping until ") || !strings.HasSuffix(label, " · Back once the release is out") {
		t.Fatalf("a sleeping worker reads %q", label)
	}
	row.Status = surface.StatusOffline
	if display := sessionDisplay(row, ended); display.Kind != "idle" || !strings.HasPrefix(display.Label, "Sleeping until ") {
		t.Fatalf("a sleeping worker that exited shows %+v, not its sleep", display)
	}
	for _, after := range []time.Duration{0, 3 * time.Hour} {
		page := f.sweepLeadWaits(t, after)
		if turns := waitingTurns(page); len(turns) != 0 || len(page.LeadHandling) != 0 {
			t.Fatalf("a sleep is someone's to act on: %+v, held %+v", turns, page.LeadHandling)
		}
	}
	if notices := f.waitNotices(t, "lead"); len(notices) != 0 || pushes.count(turnNeedsYouEvent) != 0 {
		t.Fatalf("the lead was told or the person pushed: %q, %d pushes", notices, pushes.count(turnNeedsYouEvent))
	}

	f.d.sweepEventWaits(ended.Add(89 * time.Minute))
	if wakes := eventWakes(t, f.r, "worker"); len(wakes) != 0 {
		t.Fatalf("the worker woke before its time: %q", wakes)
	}
	f.d.sweepEventWaits(ended.Add(4 * time.Hour))
	f.d.sweepEventWaits(ended.Add(5 * time.Hour))
	wakes := eventWakes(t, f.r, "worker")
	if len(wakes) != 1 || !strings.Contains(wakes[0], "the time your last turn slept until") || !strings.Contains(wakes[0], "late: Agenthail was not running then") || !strings.HasSuffix(wakes[0], "\nThat turn ended: Back once the release is out") {
		t.Fatalf("the worker woke with %q, want one wake that names the sleep and how late it is", wakes)
	}
	if row := f.row(t, "worker"); row.TurnState != nil && row.TurnState.Source == turnSourceSleep {
		t.Fatalf("the row still sleeps once it woke: %+v", row.TurnState)
	}
}

func TestANewTurnEndsTheSleepOfTheOneBefore(t *testing.T) {
	f, _, _ := eventWaitFixture(t)
	workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "Back at the release", "until": map[string]any{"kind": "time", "at": time.Now().Add(time.Hour).Format(time.RFC3339)}})
	workerTurn(t, f, f.worker, "turn-2", map[string]any{"headline": "Answered the lead"})
	f.d.sweepEventWaits(time.Now().Add(2 * time.Hour))
	if wakes := eventWakes(t, f.r, "worker"); len(wakes) != 0 {
		t.Fatalf("a sleep a later turn replaced still woke the worker: %q", wakes)
	}
}

func TestEndTurnRefusesAWaitOnAnEventThatAlreadyHappenedOrThatAlsoNamesSomeone(t *testing.T) {
	f, _, fake := eventWaitFixture(t)
	merged := openPR(fake, 7)
	fake.prs[merged] = github.PullRequest{Ref: merged, URL: merged.URL(), Title: "Done", State: "merged"}
	fake.releases[acmeApp] = github.Release{Tag: "v1.3.0", URL: "https://github.com/acme/app/releases/tag/v1.3.0"}
	open := openPR(fake, 8)
	task, err := f.r.CreateTask("worker", "lead", "Merge it", time.Now())
	if err != nil {
		t.Fatal(err)
	}
	if _, err := f.d.settleTask("lead", registry.TaskSettlement{State: registry.TaskDone, Kind: registry.TaskKindTurn}); err != nil {
		t.Fatal(err)
	}
	cases := []struct {
		until map[string]any
		extra map[string]any
		says  string
	}{
		{until: map[string]any{"kind": "pr", "target": merged.URL()}, says: "already merged"},
		{until: map[string]any{"kind": "release", "target": "acme/app", "after": "v1.2.0"}, says: "already v1.3.0, not v1.2.0"},
		{until: map[string]any{"kind": "task", "target": fmt.Sprint(task.ID)}, says: "is already done"},
		{until: map[string]any{"kind": "turn", "target": "worker"}, says: "names you"},
		{until: map[string]any{"kind": "turn", "target": "lead"}, says: "lead is your spawner: its messages already wake you"},
		{until: map[string]any{"kind": "time", "at": "18:47"}, says: "A clock time alone is refused"},
		{until: map[string]any{"kind": "time", "after": 8 * 24 * 60}, says: "more than 7 days away"},
		{until: map[string]any{"kind": "time", "after": "30", "hours": 2}, says: "ends at its time"},
		{until: map[string]any{"kind": "time", "at": time.Now().Add(30 * time.Second).Format(time.RFC3339)}, says: "less than a minute away"},
		{until: map[string]any{"kind": "time", "at": time.Now().Add(-time.Hour).Format(time.RFC3339)}, says: "has passed"},
		{until: map[string]any{"kind": "pr", "target": open.URL()}, extra: map[string]any{"waitingOn": "Merge it"}, says: "not both"},
		{until: map[string]any{"kind": "pr", "target": open.URL(), "hours": 200}, says: "1 to 168"},
	}
	for _, c := range cases {
		request := map[string]any{"headline": "Ready", "until": c.until}
		for key, value := range c.extra {
			request[key] = value
		}
		out, refused := callMCP(t, f.worker, "agenthail_end_turn", request)
		if !refused || !strings.Contains(fmt.Sprint(out), c.says) {
			t.Errorf("until %v: refused %v with %v, want it to say %q", c.until, refused, out, c.says)
		}
	}
}

func TestAWaitOnTheNextReleaseReadsItWithTheWatchedPullRequestsAndWakesOnANewTag(t *testing.T) {
	f, _, fake := eventWaitFixture(t)
	fake.releases[acmeApp] = github.Release{Tag: "v1.2.0"}
	watched := linkWatched(t, f.r, "lead", 12)
	fake.setStatus(openStatus(watched, "aaaaaaa1111"))
	workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "The fix is merged", "until": map[string]any{"kind": "release", "target": "acme/app"}})
	if row := f.row(t, "worker"); row.TurnState == nil || turnStateLabel(row.TurnState, time.Now()) != "Waiting for the next app release" {
		t.Fatalf("the row of a worker waiting on a release reads %+v", row.TurnState)
	}

	fake.watchReads, fake.releaseReads = nil, nil
	now := time.Now()
	f.sweepPRs(t, now)
	if len(fake.watchReads) != 1 || len(fake.watchReads[0]) != 1 || len(fake.releaseReads[0]) != 1 {
		t.Fatalf("the sweep read %v and releases %v, want one request for both", fake.watchReads, fake.releaseReads)
	}
	if wakes := eventWakes(t, f.r, "worker"); len(wakes) != 0 {
		t.Fatalf("the release it had woke it: %q", wakes)
	}
	fake.releases[acmeApp] = github.Release{Tag: "v1.3.0", URL: "https://github.com/acme/app/releases/tag/v1.3.0"}
	f.sweepPRs(t, now.Add(prwatch.SweepEvery))
	if wakes := eventWakes(t, f.r, "worker"); len(wakes) != 1 || !strings.Contains(wakes[0], "acme/app published release v1.3.0") {
		t.Fatalf("the new release woke the worker with %q", wakes)
	}
}

func TestAWaitOnAnotherSessionsTurnWakesWithWhatThatTurnSaid(t *testing.T) {
	f, _, _ := eventWaitFixture(t)
	endTurnAs(t, f, f.lead, "lead", "lead-1", map[string]any{"headline": "Handed the schema change over", "until": map[string]any{"kind": "turn", "target": "worker"}})
	if row := f.row(t, "lead"); row.TurnState == nil || turnStateLabel(row.TurnState, time.Now()) != "Waiting for "+f.d.answerTarget("worker")+"'s turn" {
		t.Fatalf("the row of a lead waiting on a turn reads %+v", row.TurnState)
	}
	turnEnds := func() []string {
		var said []string
		for _, wake := range eventWakes(t, f.r, "lead") {
			if strings.Contains(wake, "ended a turn") {
				said = append(said, wake)
			}
		}
		return said
	}
	f.d.sweepEventWaits(time.Now())
	if wakes := turnEnds(); len(wakes) != 0 {
		t.Fatalf("the worker's earlier turns woke the lead: %q", wakes)
	}
	workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "Merged the schema change"})
	f.d.sweepEventWaits(time.Now())
	f.d.sweepEventWaits(time.Now())
	if wakes := turnEnds(); len(wakes) != 1 || !strings.Contains(wakes[0], `ended a turn: "Merged the schema change"`) {
		t.Fatalf("the worker's turn woke the lead with %q", wakes)
	}
}

func TestAParentWaitingOnItsTaskIsWokenOnceWhetherOrNotTheTasksOwnNoticeWasArmed(t *testing.T) {
	for _, armed := range []bool{false, true} {
		f, _, _ := eventWaitFixture(t)
		task, err := f.r.CreateTask("worker", "lead", "Merge the schema change", time.Now())
		if err != nil {
			t.Fatal(err)
		}
		if armed {
			if err := f.r.ArmTaskWake(task.ID); err != nil {
				t.Fatal(err)
			}
		}
		workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "Handed the merge over", "until": map[string]any{"kind": "task", "target": fmt.Sprint(task.ID)}})
		if _, err := f.d.settleTask("lead", registry.TaskSettlement{State: registry.TaskDone, Kind: registry.TaskKindTurn, Result: "merged"}); err != nil {
			t.Fatal(err)
		}
		f.d.sweepEventWaits(time.Now())
		for range 2 {
			f.d.deliverTaskWakes()
			f.d.sweepEventWaits(time.Now())
		}
		if wakes := eventWakes(t, f.r, "worker"); len(wakes) != 1 || !strings.Contains(wakes[0], "'s task is done.") || !strings.Contains(wakes[0], fmt.Sprintf("\nIt is task %d. Read it with agenthail_result", task.ID)) {
			t.Fatalf("armed %v: the settled task woke its waiting parent with %q, want one notice", armed, wakes)
		}
		if row := f.row(t, "worker"); row.TurnState == nil || row.TurnState.State != turnDone {
			t.Fatalf("armed %v: the row still waits once the task settled: %+v", armed, row.TurnState)
		}
	}
}

func TestAWaitThatNeverHappensEndsAtItsHoursAndTellsTheAgentWhy(t *testing.T) {
	f, _, fake := eventWaitFixture(t)
	ref := openPR(fake, 1485)
	workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "The login fix is ready", "until": map[string]any{"kind": "pr", "target": ref.URL(), "hours": 2}})
	f.d.sweepEventWaits(time.Now().Add(time.Hour))
	if wakes := eventWakes(t, f.r, "worker"); len(wakes) != 0 {
		t.Fatalf("the wait ended early: %q", wakes)
	}
	f.d.sweepEventWaits(time.Now().Add(3 * time.Hour))
	if wakes := eventWakes(t, f.r, "worker"); len(wakes) != 1 || !strings.Contains(wakes[0], "Pull request #1485 has not merged or closed in 2 hours, so the wait on it ended") || agentOnlyWord(surface.NoticeNews(wakes[0])) != "" {
		t.Fatalf("the deadline woke the worker with %q", wakes)
	}
	if page := freshDecisions(t, f.d); len(waitingTurns(page)) != 0 {
		t.Fatalf("a wait that ran out reached Needs you: %+v", waitingTurns(page))
	}
}

func TestATurnWaitingOnAnEventIsNotToldItAskedNoOne(t *testing.T) {
	f, _, fake := eventWaitFixture(t)
	ref := openPR(fake, 1485)
	headline := "The login fix is ready"
	workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": headline, "until": map[string]any{"kind": "pr", "target": ref.URL()}})
	f.d.recordTurnJudgment(registry.TurnJudgment{SessionID: "worker", TurnID: "turn-1", EndedAt: time.Now(), JudgedAt: time.Now(), State: turnWaitingPerson,
		Needs: 0.8, Headline: headline, Ending: "Idle until #1485 merges. Should I start on the next item meanwhile?"})
	f.d.background.wait()
	if told := f.askedNotices(t, "worker"); len(told) != 0 {
		t.Fatalf("a turn that waits on an event was told it asked no one: %q", told)
	}
	if row := f.row(t, "worker"); row.TurnState == nil || turnStateLabel(row.TurnState, time.Now()) != "Waiting for PR #1485" {
		t.Fatalf("the judge moved the row of a turn waiting on an event: %+v", row.TurnState)
	}
}
