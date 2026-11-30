package daemon

import (
	"context"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/testkit"
)

func TestALeadWaitingOnThePersonOrBusyStillHoldsItsWorkersWaitAndAsk(t *testing.T) {
	waits := []struct {
		name  string
		raise func(t *testing.T, f *mcpAnswerFixture)
	}{
		{"end_turn wait", func(t *testing.T, f *mcpAnswerFixture) {
			workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "Plan is ready", "waitingOn": "Pick the migration order"})
		}},
		{"judged question", func(t *testing.T, f *mcpAnswerFixture) {
			workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "Plan is ready"})
			if err := f.r.RecordTurnJudgment(registry.TurnJudgment{SessionID: "worker", TurnID: "turn-1", EndedAt: time.Now(), State: turnWaitingPerson, Needs: 0.9, NeedsTail: 0.9, Ending: "Should the migration run before or after the deploy?", Headline: "Plan is ready"}); err != nil {
				t.Fatal(err)
			}
			f.d.background.wait()
		}},
	}
	leads := []struct {
		name string
		lead func(t *testing.T, f *mcpAnswerFixture)
	}{
		{"its turn ended waiting on the person", func(t *testing.T, f *mcpAnswerFixture) {
			endTurnAs(t, f, f.lead, "lead", "lead-1", map[string]any{"headline": "Blocked", "waitingOn": "Sign in to the build service", "waitingFor": "person"})
			if row := f.row(t, "lead"); row.TurnState == nil || row.TurnState.State != turnWaitingPerson {
				t.Fatalf("the lead does not wait on the person: %+v", row.TurnState)
			}
		}},
		{"it is busy", func(t *testing.T, f *mcpAnswerFixture) {
			observed := f.surface.sessions["lead"]
			f.surface.observations["lead"] = &surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "lead-1"}
			f.d.observeSession(t.Context(), f.surface, &observed)
		}},
	}
	for _, lc := range leads {
		for _, wc := range waits {
			t.Run(lc.name+"/"+wc.name, func(t *testing.T) {
				leadHoldsItsWorker(t, wc.raise, lc.lead, wc.name == "end_turn wait")
			})
		}
	}
}

func leadHoldsItsWorker(t *testing.T, raise, lead func(*testing.T, *mcpAnswerFixture), listed bool) {
	t.Helper()
	f, pushes := leadWaitFixture(t)
	raise(t, f)
	lead(t, f)
	before := pushes.count(turnNeedsYouEvent)

	for _, after := range []time.Duration{0, 3 * time.Hour} {
		page := f.sweepLeadWaits(t, after)
		for _, turn := range waitingTurns(page) {
			if turn.SessionID == "worker" {
				t.Fatalf("the worker's wait passed over its lead to the person: %+v", turn)
			}
		}
		held := false
		for _, item := range page.LeadHandling {
			held = held || item.SessionID == "worker" && item.HeldBy == "lead"
		}
		if listed && !held {
			t.Fatalf("the lead does not hold its worker's wait: %+v", page.LeadHandling)
		}
		if row := f.row(t, "worker"); row.TurnState == nil || row.TurnState.State != turnWaitingWork || !row.TurnState.OnLead || row.TurnState.Escalated {
			t.Fatalf("the worker's wait is not on its lead: %+v", row.TurnState)
		}
	}
	if got := pushes.count(turnNeedsYouEvent); got != before {
		t.Fatalf("the worker's wait pushed to the person: %d pushes, %d before", got, before)
	}
	if notices := f.waitNotices(t, "lead"); len(notices) != 2 || !strings.Contains(notices[0], "is waiting on you") {
		t.Fatalf("the lead was not told and reminded once: %q", notices)
	}

	if out, refused := callMCP(t, f.worker, "agenthail_ask", map[string]any{"title": "Which branch", "questions": []any{map[string]any{"question": "Main or a release branch?", "options": []any{map[string]any{"label": "Main"}, map[string]any{"label": "Release"}}}}}); refused {
		t.Fatalf("the worker's ask: %v", out)
	}
	f.d.discoverCatalog(t.Context())
	f.d.sweepAsks(t.Context(), time.Now().Add(3*time.Hour))
	asks, err := f.r.OpenAsks()
	if err != nil {
		t.Fatal(err)
	}
	routed := false
	for _, ask := range asks {
		if ask.SessionID == "worker" {
			routed = ask.RoutedTo == "lead"
		}
	}
	if !routed {
		t.Fatalf("the worker's ask left its lead: %+v", asks)
	}
}

func TestAWorkersPromptAndWaitPassOverALeadWhoseComputerStopsAnsweringWithTheReason(t *testing.T) {
	l := leadOnTheOtherHost(t)
	observed, err := l.laptop.reg.Session(l.worker)
	if err != nil {
		t.Fatal(err)
	}
	observe := func(observation *surface.TurnObservation) {
		l.laptop.daemon.observeSession(t.Context(), turnsObserved{l.laptop.fake, observation}, observed)
	}
	observe(&surface.TurnObservation{Status: surface.StatusIdle})
	observe(&surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "turn-1"})
	if _, err := l.laptop.reg.EndTurn(registry.TurnEnd{SessionID: l.worker, Headline: "Ready", Source: registry.TurnSourceTool, WaitingOn: "Merge the schema change"}, "turn-1", time.Now()); err != nil {
		t.Fatal(err)
	}
	observe(&surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "turn-1", Reply: &surface.ReplyResult{Text: "reply", Done: true}})
	l.laptop.daemon.background.wait()

	l.vps.stop()
	testkit.Eventually(t, "the lead's computer marked unreachable", 10*time.Second, func() bool {
		hosts, err := l.laptop.reg.ListHosts()
		return err == nil && len(hosts) == 1 && hosts[0].State == hostStateUnreachable
	})
	window := l.laptop.daemon.askRemindAfter()
	sweep := func(after time.Duration) decisionsPage {
		l.laptop.daemon.sweepLeadWaits(t.Context(), time.Now().Add(after))
		l.laptop.daemon.background.wait()
		return freshDecisions(t, l.laptop.daemon)
	}
	if page := sweep(0); len(waitingTurns(page)) != 0 {
		t.Fatalf("the wait moved as soon as the lead's computer stopped answering: %+v", page)
	}
	page := sweep(window + time.Minute)
	if turns := waitingTurns(page); len(turns) != 1 || !strings.HasPrefix(turns[0].Reason, "Merge the schema change (@widget-lead is on a computer that has not answered since ") {
		t.Fatalf("the wait did not reach the person saying why: %+v", page)
	}

	ask := l.prompt(t, "prompt-1")
	if ask.RoutedTo != "vps-a" {
		t.Fatalf("routed to %q, want the project's lead on the paired host", ask.RoutedTo)
	}
	routedTo := func() string {
		got, _, err := l.laptop.reg.Ask(ask.ID)
		if err != nil {
			t.Fatal(err)
		}
		return got.RoutedTo
	}
	l.laptop.daemon.sweepAsks(t.Context(), time.Now())
	if got := routedTo(); got != "vps-a" {
		t.Fatalf("the prompt moved to %q as soon as the lead's computer stopped answering", got)
	}
	l.laptop.daemon.sweepAsks(t.Context(), time.Now().Add(l.laptop.daemon.permissionRemindAfter()+window+time.Minute))
	if got := routedTo(); got != registry.AskToPerson {
		t.Fatalf("after the window the prompt is with %q, want the person", got)
	}
}

func TestATurnOfASessionWithNoHearerThatEndedWithoutAWaitNeedsThePersonOnlyWhenItAsksSomething(t *testing.T) {
	for _, tc := range []struct {
		name   string
		ending string
		needs  float64
		listed bool
	}{
		{"work in progress", "Reviewing PR #12 now; I will check on the worker as it reports.", 0.06, false},
		{"a question in prose", "Should the release go out tonight or on Monday?", 0.9, true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			f, pushes := leadWaitFixture(t)
			endTurnAs(t, f, f.lead, "lead", "lead-1", map[string]any{"headline": "Reviewing the worker PRs"})
			if err := f.r.RecordTurnJudgment(registry.TurnJudgment{SessionID: "lead", TurnID: "lead-1", EndedAt: time.Now(), State: turnWaitingPerson, Needs: tc.needs, NeedsTail: tc.needs, Ending: tc.ending, Headline: "Reviewing the worker PRs"}); err != nil {
				t.Fatal(err)
			}
			f.d.background.wait()
			listed := false
			for _, turn := range waitingTurns(freshDecisions(t, f.d)) {
				listed = listed || turn.SessionID == "lead"
			}
			if listed != tc.listed {
				t.Fatalf("in the person's Needs you = %t, want %t", listed, tc.listed)
			}
			row := f.row(t, "lead")
			if tc.listed && (row.TurnState == nil || row.TurnState.State != turnWaitingPerson) || !tc.listed && (row.TurnState == nil || row.TurnState.State != turnDone) {
				t.Fatalf("the lead's row = %+v", row.TurnState)
			}
			if !tc.listed && pushes.count(turnNeedsYouEvent) != 0 {
				t.Fatalf("a turn that asks nothing pushed %d times", pushes.count(turnNeedsYouEvent))
			}
		})
	}
}

// turnsObserved reports one turn observation for every session, so a paired host's worker can complete a turn.
type turnsObserved struct {
	*federatedSurface
	observation *surface.TurnObservation
}

func (o turnsObserved) Observe(context.Context, *surface.Session) (*surface.TurnObservation, error) {
	return o.observation, nil
}
