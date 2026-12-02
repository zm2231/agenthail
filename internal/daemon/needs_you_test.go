package daemon

import (
	"bufio"
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"slices"
	"strings"
	"testing"
	"time"
	"unicode/utf8"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

// seen is how one session reads on every surface that says whether it needs the person.
type seen struct {
	label     string
	attention string
	running   bool
	needsYou  bool
	counted   bool
	decision  bool
	held      bool
}

func (f *mcpAnswerFixture) seen(t *testing.T, id string) seen {
	t.Helper()
	f.d.discoverCatalog(t.Context())
	var got seen
	row := f.row(t, id)
	got.label = row.Display.Label
	if row.Attention != nil {
		got.attention = row.Attention.Kind
	}
	all, err := f.d.readSessionView(t.Context(), sessionViewRequest{Scope: "all", Limit: 50})
	if err != nil {
		t.Fatal(err)
	}
	got.running = f.viewHas(t, sessionViewRequest{Scope: "running", Limit: 50}, id)
	got.needsYou = f.viewHas(t, sessionViewRequest{Scope: "all", Limit: 50, Filters: SessionViewFilters{Attention: true}}, id)
	got.counted = all.View != nil && all.View.Summary.AttentionFamilies > 0
	page := freshDecisions(t, f.d)
	got.decision = slices.ContainsFunc(page.Decisions, func(item decisionItem) bool { return item.SessionID == id })
	got.held = slices.ContainsFunc(page.LeadHandling, func(item leadHandledItem) bool { return item.SessionID == id })
	return got
}

func (f *mcpAnswerFixture) snapshotRow(t *testing.T, id string) dashboardSession {
	t.Helper()
	response := getSnapshot(t, f.d.dashboardHandler(&dashboardServer{token: "secret"}), "/api/v1/snapshot", "")
	var state struct {
		Sessions []dashboardSession `json:"sessions"`
	}
	if response.Code != http.StatusOK || json.Unmarshal(response.Body.Bytes(), &state) != nil {
		t.Fatalf("snapshot %d %s", response.Code, response.Body)
	}
	for _, row := range state.Sessions {
		if row.ID == id {
			return row
		}
	}
	t.Fatalf("%s is not in the snapshot", id)
	return dashboardSession{}
}

func (f *mcpAnswerFixture) viewHas(t *testing.T, request sessionViewRequest, id string) bool {
	t.Helper()
	view, err := f.d.readSessionView(t.Context(), request)
	if err != nil {
		t.Fatal(err)
	}
	for _, family := range view.View.Families {
		if slices.ContainsFunc(family.Members, func(member SessionViewMember) bool { return member.ID == id && !member.ContextOnly }) {
			return true
		}
	}
	return false
}

func (f *mcpAnswerFixture) setSession(t *testing.T, id string, change func(*surface.Session)) {
	t.Helper()
	session := f.surface.sessions[id]
	change(&session)
	f.surface.sessions[id] = session
	if err := f.r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
}

func needsThePerson(got seen) bool {
	return got.needsYou && got.counted && got.decision && !got.held && !got.running
}

func TestAWorkersPromptItsLeadHoldsReadsAsWaitingOnTheLeadAndNeverAsNeedingThePerson(t *testing.T) {
	f, _ := leadWaitFixture(t)
	f.setSession(t, "worker", func(s *surface.Session) {
		s.Status = surface.StatusBusy
		s.WaitingOn = &surface.Waiting{ID: "worker-prompt", Kind: surface.WaitingApproval, Answerable: true}
	})
	f.open(t, "worker", "worker-prompt")

	got := f.seen(t, "worker")
	if got.label != "Waiting on @captain" || got.attention != "" || got.needsYou || got.counted || got.decision || !got.held || !got.running {
		t.Fatalf("a prompt the lead holds reads %+v", got)
	}
	if row := f.snapshotRow(t, "worker"); row.Attention != nil || row.Display == nil || row.Display.Label != "Waiting on @captain" {
		t.Fatalf("the snapshot reads the held prompt as %+v %+v", row.Attention, row.Display)
	}

	endTurnAs(t, f, f.lead, "lead", "turn-1", map[string]any{"headline": "Ready", "waitingOn": "Pick a layout"})
	if got := f.seen(t, "worker"); got.label != "Waiting on @captain" || got.needsYou || got.decision || !got.held {
		t.Fatalf("with its lead waiting on the person the prompt reads %+v", got)
	}
}

func TestAReplacedLeadsRequestIsNeitherNeedsYouNorLabelledAsWaitingOnYou(t *testing.T) {
	f, _ := leadWaitFixture(t)
	specs, err := f.r.Coordinators()
	if err != nil || len(specs) != 1 {
		t.Fatalf("coordinators %+v %v", specs, err)
	}
	if _, err := f.r.HandOverCoordinator(specs[0], "lead", "worker", registry.CoordinatorHandover{ChangedBy: "daemon", Reason: "replaced"}); err != nil {
		t.Fatal(err)
	}
	f.setSession(t, "lead", func(s *surface.Session) {
		s.Status = surface.StatusBusy
		s.WaitingOn = &surface.Waiting{ID: "lead-prompt", Kind: surface.WaitingApproval, Answerable: true}
	})
	f.open(t, "lead", "lead-prompt")

	got := f.seen(t, "lead")
	if got.label != "Replaced lead's request" || got.attention != "replacedRequest" || got.needsYou || got.counted || got.decision || got.held || !got.running {
		t.Fatalf("a replaced lead's request reads %+v", got)
	}
}

func TestATurnThatEndedWithoutWaitingOnIsNotInNeedsYouAndItsAgentIsToldOnce(t *testing.T) {
	f, pushes := leadWaitFixture(t)
	headline := "Call QA fix passed the 32-call check; final test sets run after the nightly"
	judge := func(turnID string) {
		t.Helper()
		f.d.recordTurnJudgment(registry.TurnJudgment{SessionID: "lead", TurnID: turnID, EndedAt: time.Now(), JudgedAt: time.Now(), State: turnWaitingPerson,
			Needs: 0.78, Headline: headline, Ending: "The final test sets run after the nightly. Your decision on shipping versus continuing to iterate is still open."})
		f.d.background.wait()
	}
	endTurnAs(t, f, f.lead, "lead", "turn-1", map[string]any{"headline": headline})
	judge("turn-1")

	if got := f.seen(t, "lead"); got.label == "Needs you" || got.needsYou || got.counted || got.decision {
		t.Fatalf("a turn that ended without waitingOn reads %+v", got)
	}
	if state := f.snapshotRow(t, "lead").TurnState; state == nil || state.State != turnDone {
		t.Fatalf("the snapshot's turn state = %+v", state)
	}
	if n := pushes.count(turnNeedsYouEvent); n != 0 {
		t.Fatalf("a turn that ended without waitingOn pushed %d times", n)
	}
	told := f.askedNotices(t, "lead")
	if len(told) != 1 || !strings.Contains(told[0], "agenthail_ask") || !strings.Contains(told[0], "waitingOn") {
		t.Fatalf("the agent was told %q", told)
	}

	judge("turn-1")
	endTurnAs(t, f, f.lead, "lead", "turn-2", map[string]any{"headline": headline})
	if _, err := f.r.QueueMessageWithOptions("lead", "Any update on the call QA fix?", "", surface.SendOptions{SourceSessionID: "worker"}); err != nil {
		t.Fatal(err)
	}
	judge("turn-2")
	if told := f.askedNotices(t, "lead"); len(told) != 1 {
		t.Fatalf("a turn judged again, or the turn after a told one, told the agent again: %q", told)
	}

	if _, err := f.r.QueueMessageWithOptions("lead", "How is the call QA fix?", "", surface.SendOptions{SourceSessionID: "worker"}); err != nil {
		t.Fatal(err)
	}
	endTurnAs(t, f, f.lead, "lead", "turn-3", map[string]any{"headline": headline})
	judge("turn-3")
	if told := f.askedNotices(t, "lead"); len(told) != 2 {
		t.Fatalf("a turn a message started was not told: %q", told)
	}
}

func (f *mcpAnswerFixture) askedNotices(t *testing.T, sessionID string) []string {
	t.Helper()
	rows, err := f.r.ListQueue(true, nil)
	if err != nil {
		t.Fatal(err)
	}
	var notices []string
	for _, row := range rows {
		if row.SessionID == sessionID && row.SourceSessionID == surface.SystemSessionID && strings.Contains(row.Message, "no one was asked") {
			notices = append(notices, row.Message)
		}
	}
	return notices
}

// A terminal session never calls end_turn, so its judged wait has no headline; it is what showed in Needs you with no words.
func TestATurnJudgedWaitingWithNoHeadlineSaysItInItsReplysWords(t *testing.T) {
	f, _ := leadWaitFixture(t)
	replyTurnAs(t, f, "lead", "turn-1")
	ending := "2. **Database password:** rotate it when you get to it. Want me to delete `old.db`?"
	if err := f.r.RecordTurnJudgment(registry.TurnJudgment{SessionID: "lead", TurnID: "turn-1", EndedAt: time.Now(), State: turnWaitingPerson, Ending: ending, Facts: registry.TurnFacts{Typed: true}}); err != nil {
		t.Fatal(err)
	}

	if got := f.seen(t, "lead"); got.label != "Needs you" || !needsThePerson(got) {
		t.Fatalf("a judged wait with no headline reads %+v", got)
	}
	page := freshDecisions(t, f.d)
	want := "Database password: rotate it when you get to it. Want me to delete old.db?"
	if turns := waitingTurns(page); len(turns) != 1 || turns[0].Reason != want {
		t.Fatalf("the judged wait's decision = %+v, want reason %q", page.Decisions, want)
	}

	replyTurnAs(t, f, "lead", "turn-2")
	long := strings.Repeat("The migration touches every table in the billing schema. ", 4) + "Should I run it now?"
	if err := f.r.RecordTurnJudgment(registry.TurnJudgment{SessionID: "lead", TurnID: "turn-2", EndedAt: time.Now(), State: turnWaitingPerson, Ending: long, Facts: registry.TurnFacts{Typed: true}}); err != nil {
		t.Fatal(err)
	}
	page = freshDecisions(t, f.d)
	if turns := waitingTurns(page); len(turns) != 1 || utf8.RuneCountInString(turns[0].Reason) > waitingOnRunes || !strings.HasPrefix(turns[0].Reason, "The migration touches") {
		t.Fatalf("a long reply's wait = %+v, want its reply cut to %d characters", page.Decisions, waitingOnRunes)
	}
}

func TestATurnJudgedWaitingThatSaysNothingIsNotInNeedsYou(t *testing.T) {
	f, _ := leadWaitFixture(t)
	replyTurnAs(t, f, "lead", "turn-1")
	if err := f.r.RecordTurnJudgment(registry.TurnJudgment{SessionID: "lead", TurnID: "turn-1", EndedAt: time.Now(), State: turnWaitingPerson}); err != nil {
		t.Fatal(err)
	}

	if got := f.seen(t, "lead"); got.label == "Needs you" || got.attention != "" || got.needsYou || got.counted || got.decision || got.held {
		t.Fatalf("a judged wait that says nothing reads %+v", got)
	}
}

func TestABusySessionWhoseLastTurnWaitsOnThePersonIsInNeedsYouNotWorking(t *testing.T) {
	f, _ := leadWaitFixture(t)
	endTurnAs(t, f, f.lead, "lead", "turn-1", map[string]any{"headline": "Ready", "waitingOn": "Approve the schema change"})
	f.setSession(t, "lead", func(s *surface.Session) { s.Status = surface.StatusBusy })

	if got := f.seen(t, "lead"); got.attention != attentionTurn || !needsThePerson(got) {
		t.Fatalf("a busy session whose turn waits on the person reads %+v", got)
	}
}

func TestALeadsWaitOnThePersonOutranksItsWorkingCrew(t *testing.T) {
	f, _ := leadWaitFixture(t)
	endTurnAs(t, f, f.lead, "lead", "turn-1", map[string]any{"headline": "Proposed a cleanup", "waitingOn": "Pick which cuts to make"})
	f.d.recordTurnJudgment(registry.TurnJudgment{SessionID: "lead", TurnID: "turn-1", EndedAt: time.Now(), JudgedAt: time.Now(), State: turnWaitingWork, Headline: "Proposed a cleanup", Facts: registry.TurnFacts{ChildrenWorking: 2, Children: []string{"worker", "other-worker"}}})

	if got := f.seen(t, "lead"); got.label != "Needs you" || got.attention != attentionTurn || !needsThePerson(got) {
		t.Fatalf("a lead waiting on the person while its crew works reads %+v", got)
	}
	if row := f.snapshotRow(t, "lead"); row.TurnState == nil || row.TurnState.State != turnWaitingPerson || row.TurnState.Reason != "Pick which cuts to make" || row.Display.Label != "Needs you" {
		t.Fatalf("the snapshot shows %+v %+v", row.TurnState, row.Display)
	}
}

func TestAWaitItsHearerPassedOnOutranksTheWorkersOwnCrew(t *testing.T) {
	f, _ := leadWaitFixture(t)
	workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "Ready", "waitingOn": "Approve the schema change"})
	f.sweepLeadWaits(t, 0)
	if out, refused := callMCP(t, f.lead, "agenthail_answer", map[string]any{"requestId": "turn:turn-1", "sessionId": "worker", "decision": "escalate", "message": "it changes billing"}); refused {
		t.Fatalf("the hearer could not pass the wait on: %v", out)
	}
	f.d.background.wait()
	f.d.recordTurnJudgment(registry.TurnJudgment{SessionID: "worker", TurnID: "turn-1", EndedAt: time.Now(), JudgedAt: time.Now(), State: turnWaitingWork, Headline: "Ready", Facts: registry.TurnFacts{ChildrenWorking: 1, Children: []string{"helper"}}})

	if got := f.seen(t, "worker"); got.label != "Needs you" || !needsThePerson(got) {
		t.Fatalf("a passed-on wait whose session has a working child reads %+v", got)
	}
}

func TestAWaitThePersonSetsAsideLeavesNeedsYouAndItsLabelUntilTheNextWait(t *testing.T) {
	f, _ := leadWaitFixture(t)
	endTurnAs(t, f, f.lead, "lead", "turn-1", map[string]any{"headline": "Ready", "waitingOn": "Approve the schema change"})
	if got := f.seen(t, "lead"); got.label != "Needs you" || !needsThePerson(got) {
		t.Fatalf("the wait reads %+v", got)
	}

	mustDismiss(t, f.d, dashboardActionRequest{SessionID: "lead"})
	got := f.seen(t, "lead")
	if got.label != "Set aside" || got.attention != "" || got.needsYou || got.counted || got.decision {
		t.Fatalf("a wait set aside reads %+v", got)
	}
	mustDismiss(t, f.d, dashboardActionRequest{SessionID: "lead"})

	endTurnAs(t, f, f.lead, "lead", "turn-2", map[string]any{"headline": "Ready again", "waitingOn": "Approve the migration"})
	if got := f.seen(t, "lead"); got.label != "Needs you" || !needsThePerson(got) {
		t.Fatalf("the next wait reads %+v", got)
	}
}

func TestASessionThatNeedsYouReadsNeedsYouWhileMessagesWaitForIt(t *testing.T) {
	f, _ := leadWaitFixture(t)
	endTurnAs(t, f, f.lead, "lead", "turn-1", map[string]any{"headline": "Ready", "waitingOn": "Approve the schema change"})
	if err := f.r.QueueMessage("lead", "a worker's note"); err != nil {
		t.Fatal(err)
	}
	if f.r.QueueCount("lead") != 1 {
		t.Fatalf("queued %d messages", f.r.QueueCount("lead"))
	}
	got := f.seen(t, "lead")
	if got.label != "Needs you" || !needsThePerson(got) {
		t.Fatalf("a wait with a message queued for it reads %+v", got)
	}
	if row := f.snapshotRow(t, "lead"); row.Display.Label != "Needs you" || row.Display.Detail != "1 message waiting" {
		t.Fatalf("the snapshot shows %+v", row.Display)
	}
}

func TestAnOfflineOrUnreachableSessionThatNeedsYouReadsNeedsYou(t *testing.T) {
	for status, detail := range map[surface.SessionStatus]string{surface.StatusOffline: "Offline", surface.StatusUnknown: "Unavailable"} {
		t.Run(string(status), func(t *testing.T) {
			f, _ := leadWaitFixture(t)
			endTurnAs(t, f, f.lead, "lead", "turn-1", map[string]any{"headline": "Ready", "waitingOn": "Approve the schema change"})
			f.setSession(t, "lead", func(session *surface.Session) { session.Status = status })
			got := f.seen(t, "lead")
			if got.label != "Needs you" || !needsThePerson(got) {
				t.Fatalf("a %s session whose turn waits on the person reads %+v", status, got)
			}
			if row := f.snapshotRow(t, "lead"); row.Display.Label != "Needs you" || !strings.HasPrefix(row.Display.Detail, detail) {
				t.Fatalf("the snapshot shows %+v", row.Display)
			}
		})
	}
}

func TestARowReadInAnotherStateThanTheViewIsDecidedForTheStateItIsIn(t *testing.T) {
	f, _ := leadWaitFixture(t)
	endTurnAs(t, f, f.lead, "lead", "turn-1", map[string]any{"headline": "Ready", "waitingOn": "Approve the migration"})
	f.d.discoverCatalog(t.Context())
	mustDismiss(t, f.d, dashboardActionRequest{SessionID: "lead"})
	f.d.discoverCatalog(t.Context())
	presenter, err := f.d.settledRowPresenter(t.Context(), time.Now())
	if err != nil {
		t.Fatal(err)
	}

	earlier := f.row(t, "lead")
	end, state := *earlier.EndTurn, *earlier.TurnState
	end.WaitingOn, state.Reason = "Approve the schema change", "Approve the schema change"
	earlier.EndTurn, earlier.TurnState = &end, &state
	presenter.present(&earlier, "lead")
	if earlier.Attention == nil || earlier.Attention.Kind != attentionTurn || earlier.Display.Label != "Needs you" {
		t.Fatalf("an earlier wait the person never set aside reads %+v %q", earlier.Attention, earlier.Display.Label)
	}

	settled := f.row(t, "lead")
	presenter.present(&settled, "lead")
	if settled.Attention != nil || settled.Display.Label != "Set aside" {
		t.Fatalf("the wait the person set aside reads %+v %q", settled.Attention, settled.Display.Label)
	}
}

func replyTurnAs(t *testing.T, f *mcpAnswerFixture, sessionID, id string) {
	t.Helper()
	observed := f.surface.sessions[sessionID]
	for _, observation := range []*surface.TurnObservation{{Status: surface.StatusIdle}, {Status: surface.StatusBusy, ActiveTurnID: id}, {Status: surface.StatusIdle, CompletedTurnID: id, Reply: &surface.ReplyResult{Text: "reply", Done: true}}} {
		f.surface.observations[sessionID] = observation
		f.d.observeSession(t.Context(), f.surface, &observed)
	}
	f.d.background.wait()
}

func TestAJudgedWaitsReplyWordsKeepWhatIsNotMarkdown(t *testing.T) {
	f, _ := leadWaitFixture(t)
	for i, c := range []struct{ ending, want string }{
		{"- 5 GB is left on the disk. Should I clear the cache?", "- 5 GB is left on the disk. Should I clear the cache?"},
		{"- Should I keep artifact__v2 and the 3.5 GB *.tar files?", "Should I keep artifact__v2 and the 3.5 GB *.tar files?"},
		{"## Next step Run `make deploy` with **prod** keys?", "Next step Run make deploy with prod keys?"},
		{"Keep artifact__v2? __Approve__ __deployment__?", "Keep artifact__v2? Approve deployment?"},
	} {
		turnID := fmt.Sprint("turn-", i)
		replyTurnAs(t, f, "lead", turnID)
		if err := f.r.RecordTurnJudgment(registry.TurnJudgment{SessionID: "lead", TurnID: turnID, EndedAt: time.Now(), State: turnWaitingPerson, Ending: c.ending}); err != nil {
			t.Fatal(err)
		}
		page := freshDecisions(t, f.d)
		if turns := waitingTurns(page); len(turns) != 1 || turns[0].Reason != c.want {
			t.Fatalf("the wait ending %q = %+v, want reason %q", c.ending, page.Decisions, c.want)
		}
	}
}

func TestAJudgedWaitMovedToThePersonWithNoWordsIsNotInNeedsYouAndDoesNotPush(t *testing.T) {
	f, _ := leadWaitFixture(t)
	pushes := newPushRecorder(t, f.r)
	replyTurnAs(t, f, "lead", "turn-1")
	if err := f.r.RecordTurnJudgment(registry.TurnJudgment{SessionID: "lead", TurnID: "turn-1", EndedAt: time.Now(), JudgedAt: time.Now(), State: turnWaitingPerson}); err != nil {
		t.Fatal(err)
	}
	if moved, err := f.r.EscalateTurnJudgment("lead", "turn-1", "", time.Now()); err != nil || !moved {
		t.Fatalf("escalate the judged wait: moved %v, %v", moved, err)
	}
	judged, err := f.r.TurnJudgments("lead", 1)
	if err != nil || len(judged) != 1 || judged[0].LeadEscalated.IsZero() {
		t.Fatalf("the escalated judgment = %+v, %v", judged, err)
	}

	if got := f.seen(t, "lead"); got.label == "Needs you" || got.attention != "" || got.needsYou || got.counted || got.decision || got.held {
		t.Fatalf("an escalated wait with no words reads %+v", got)
	}
	if f.d.pushJudgedTurn(judged[0]) || pushes.count(turnNeedsYouEvent) != 0 {
		t.Fatalf("an escalated wait with no words pushed %d times", pushes.count(turnNeedsYouEvent))
	}
}

func TestAnOfflineSessionsDismissedWaitNoLongerReadsNeedsYou(t *testing.T) {
	f, _ := leadWaitFixture(t)
	endTurnAs(t, f, f.lead, "lead", "turn-1", map[string]any{"headline": "Ready", "waitingOn": "Approve the schema change"})
	f.setSession(t, "lead", func(session *surface.Session) { session.Status = surface.StatusOffline })
	if got := f.seen(t, "lead"); got.label != "Needs you" {
		t.Fatalf("before the dismissal the row reads %+v", got)
	}
	mustDismiss(t, f.d, dashboardActionRequest{SessionID: "lead"})
	got := f.seen(t, "lead")
	t.Logf("after: %+v snapshot=%+v", got, f.snapshotRow(t, "lead").Display)
	if got.label == "Needs you" || needsThePerson(got) {
		t.Fatalf("a dismissed offline wait reads %+v", got)
	}
	if row := f.snapshotRow(t, "lead"); row.Display.Label == "Needs you" {
		t.Fatalf("the snapshot shows %+v", row.Display)
	}
}

func TestAnOfflineSessionsDismissedWaitStreamsItsNewLabel(t *testing.T) {
	f, _ := leadWaitFixture(t)
	endTurnAs(t, f, f.lead, "lead", "turn-1", map[string]any{"headline": "Ready", "waitingOn": "Approve the schema change"})
	f.setSession(t, "lead", func(session *surface.Session) { session.Status = surface.StatusOffline })
	f.d.discoverCatalog(t.Context())
	f.d.publishCatalogPresence()
	_, before, err := f.r.CatalogState()
	if err != nil {
		t.Fatal(err)
	}
	mustDismiss(t, f.d, dashboardActionRequest{SessionID: "lead"})
	_, latest, err := f.r.CatalogState()
	if err != nil {
		t.Fatal(err)
	}
	server := httptest.NewServer(f.d.dashboardHandler(&dashboardServer{token: "secret"}))
	defer server.Close()
	ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
	defer cancel()
	request, err := http.NewRequestWithContext(ctx, http.MethodGet, fmt.Sprintf("%s/api/v1/catalog-events?after=%d", server.URL, before), nil)
	if err != nil {
		t.Fatal(err)
	}
	request.Header.Set("Authorization", "Bearer secret")
	response, err := http.DefaultClient.Do(request)
	if err != nil || response.StatusCode != http.StatusOK {
		t.Fatalf("catalog events: %v", err)
	}
	defer response.Body.Close()
	reader := bufio.NewReader(response.Body)
	var last *dashboardSession
	for seq := before; seq < latest; {
		event := receiveCatalogSSE(t, reader)
		seq = event.Seq
		var data struct {
			Session dashboardSession `json:"session"`
		}
		if event.Type == "session.upserted" && json.Unmarshal(event.Data, &data) == nil && data.Session.ID == "lead" {
			last = &data.Session
		}
	}
	if last == nil {
		t.Fatalf("the dismissal streamed no change to the session's row (events %d..%d)", before, latest)
	}
	if last.Display == nil || last.Display.Label == "Needs you" || last.Attention != nil {
		t.Fatalf("the streamed row reads %+v attention %+v", last.Display, last.Attention)
	}
}
