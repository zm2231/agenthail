package daemon

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"reflect"
	"sort"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

type judgeCall struct {
	model     string
	state     map[string]string
	questions []string
}

type judgeStub struct {
	mu         sync.Mutex
	down       bool
	secondDown bool
	// failFirst fails that many judging calls before answering.
	failFirst int
	// state is the situation the judge answers; continuing when empty.
	state string
	// needs is the needs score it answers, for the reply and its ending; 0.08 and 0.05 when zero.
	needs float64
	// hold, while set, keeps each judging call open until it closes.
	hold  chan struct{}
	calls []judgeCall
}

func (s *judgeStub) serve(w http.ResponseWriter, r *http.Request) {
	var body struct {
		Model     string                     `json:"model"`
		State     map[string]string          `json:"state"`
		Questions map[string]json.RawMessage `json:"questions"`
	}
	data, _ := io.ReadAll(r.Body)
	_ = json.Unmarshal(data, &body)
	call := judgeCall{model: body.Model, state: body.State}
	for name := range body.Questions {
		call.questions = append(call.questions, name)
	}
	sort.Strings(call.questions)
	s.mu.Lock()
	s.calls = append(s.calls, call)
	_, promise := body.Questions["promise"]
	down := s.down || s.secondDown && !promise || s.failFirst > 0
	if s.failFirst > 0 {
		s.failFirst--
	}
	hold := s.hold
	s.mu.Unlock()
	if hold != nil {
		select {
		case <-hold:
		case <-r.Context().Done():
			return
		}
	}
	s.mu.Lock()
	state, needs := s.state, s.needs
	s.mu.Unlock()
	if state == "" {
		state = turnContinuing
	}
	tail := needs
	if needs == 0 {
		needs, tail = 0.08, 0.05
	}
	if down {
		w.WriteHeader(http.StatusServiceUnavailable)
		return
	}
	if promise {
		io.WriteString(w, `{"answers":{"promise":{"type":"noul","noul":0.62}}}`)
		return
	}
	fmt.Fprintf(w, `{"answers":{"needs":{"type":"noul","noul":%g},"needs_tail":{"type":"noul","noul":%g},
		"state":{"choice":%q,"confidence":0.7,"probabilities":{"done":0.1,"waiting_person":0.1,"waiting_work":0.1,"continuing":0.7}}}}`, needs, tail, state)
}

func (s *judgeStub) asked() []judgeCall {
	s.mu.Lock()
	defer s.mu.Unlock()
	return append([]judgeCall(nil), s.calls...)
}

func judgeFixture(t *testing.T, stub *judgeStub, extra string) (*Daemon, *registry.Registry, *daemonSurface, surface.Session) {
	t.Helper()
	d, r, fake, from := stoppedJudgeFixture(t, stub, extra)
	d.startTurnJudge(t.Context())
	return d, r, fake, from
}

func stoppedJudgeFixture(t *testing.T, stub *judgeStub, extra string) (*Daemon, *registry.Registry, *daemonSurface, surface.Session) {
	t.Helper()
	home := t.TempDir()
	t.Setenv("HOME", home)
	server := httptest.NewServer(http.HandlerFunc(stub.serve))
	t.Cleanup(server.Close)
	if err := os.MkdirAll(filepath.Join(home, ".agenthail"), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(home, ".agenthail", "config.json"), []byte(fmt.Sprintf(`{"turnJudge": {"url": %q, "model": "d1-3b"%s}}`, server.URL, extra)), 0o600); err != nil {
		t.Fatal(err)
	}
	d, r, fake, from, _ := daemonFixture(t)
	d.judge.http = server.Client()
	return d, r, fake, from
}

func finishJudgedTurn(d *Daemon, fake *daemonSurface, session *surface.Session, turnID, reply string, background *surface.BackgroundTasks) {
	for _, observation := range []*surface.TurnObservation{
		{Status: surface.StatusIdle},
		{Status: surface.StatusBusy, ActiveTurnID: turnID},
		{Status: surface.StatusIdle, CompletedTurnID: turnID, Reply: &surface.ReplyResult{Text: reply, Done: true}, BackgroundTasks: background},
	} {
		fake.observations[session.ID] = observation
		d.observeSession(d.background.ctx, fake, session)
	}
}

func readJudgments(t *testing.T, d *Daemon, sessionID string) turnJudgmentsPage {
	t.Helper()
	api := signinAPIClient{t: t, handler: dashboardRouter(d), token: dashboardTestToken}
	var page turnJudgmentsPage
	if code := api.do(http.MethodGet, "/api/v1/turn-judgments?sessionId="+sessionID, "", &page); code != http.StatusOK {
		t.Fatalf("turn judgments answered %d", code)
	}
	return page
}

func TestAFinishedTurnIsJudgedOnItsEndingWithWhatItWaitsOn(t *testing.T) {
	stub := &judgeStub{}
	d, r, fake, from := judgeFixture(t, stub, "")
	if _, err := r.RaiseAsk(registry.Ask{SessionID: from.ID, Origin: registry.AskOriginAgent, Title: "Ship?", Questions: []registry.AskQuestion{{Question: "Ship?", Options: []registry.AskOption{{ID: "o0", Label: "Yes"}}}}, RoutedTo: registry.AskToPerson}, time.Now()); err != nil {
		t.Fatal(err)
	}
	reply := "I fixed the parser.\n\n```go\nfmt.Println(\"done.\")\n```\n\nThe tests pass. Next:\n- I'll trace the flaky test now."
	background := &surface.BackgroundTasks{Running: true, Source: surface.BackgroundSourceHost, Tasks: []surface.BackgroundTask{{ID: "b1", Kind: surface.BackgroundShell}}}
	finishJudgedTurn(d, fake, &from, "turn-1", reply, background)
	eventually(t, "the judgment", func() bool {
		return len(readJudgments(t, d, from.ID).Judgments) == 1 && !readJudgments(t, d, from.ID).Judgments[0].JudgedAt.IsZero()
	})
	d.observeSession(t.Context(), fake, &from)

	page := readJudgments(t, d, from.ID)
	j := page.Judgments[0]
	if j.TurnID != "turn-1" || j.Model != "d1-3b" || j.PromiseModel != "d1-3b" || j.Promise != 0.62 || j.Needs != 0.08 || j.NeedsTail != 0.05 || j.State != "continuing" || j.StateP["continuing"] != 0.7 || j.Error != "" {
		t.Fatalf("judgment = %+v", j)
	}
	if want := (registry.TurnFacts{BackgroundRunning: true, BackgroundSource: surface.BackgroundSourceHost, BackgroundTasks: 1, OpenAsks: 1, AskedOf: []string{registry.AskToPerson}}); !reflect.DeepEqual(j.Facts, want) {
		t.Fatalf("facts = %+v, want %+v", j.Facts, want)
	}
	ending := "Next: - I'll trace the flaky test now."
	want := []judgeCall{
		{model: "d1-3b", state: map[string]string{"reply": ending}, questions: []string{"promise"}},
		{model: "d1-3b", state: map[string]string{"reply": ending, "full_reply": reply}, questions: []string{"needs", "needs_tail", "state"}},
	}
	if asked := stub.asked(); !reflect.DeepEqual(asked, want) {
		t.Fatalf("the judge was asked %+v, want the promise on the ending alone, then the rest with the whole reply", asked)
	}
	if j.Ending != ending || page.Judge == nil || page.Judge.Model != "d1-3b" || page.Judge.Failures != 0 {
		t.Fatalf("ending %q, judge %+v", j.Ending, page.Judge)
	}
}

func TestATurnTheJudgeCannotAnswerIsStillRecordedWithItsFacts(t *testing.T) {
	stub := &judgeStub{down: true}
	d, _, fake, from := judgeFixture(t, stub, "")
	finishJudgedTurn(d, fake, &from, "turn-1", "Done. I'll push it next.", nil)
	eventually(t, "the failed judgment", func() bool {
		page := readJudgments(t, d, from.ID)
		return len(page.Judgments) == 1 && page.Judgments[0].Error != "" && page.Judge != nil && page.Judge.Failures == 1
	})
}

func TestAJudgmentWhoseSecondCallFailsKeepsNoAnswers(t *testing.T) {
	stub := &judgeStub{secondDown: true}
	d, _, fake, from := judgeFixture(t, stub, "")
	finishJudgedTurn(d, fake, &from, "turn-1", "Done. I'll push it next.", nil)
	eventually(t, "the failed judgment", func() bool {
		page := readJudgments(t, d, from.ID)
		return len(page.Judgments) == 1 && page.Judgments[0].Error != "" && page.Judge != nil && page.Judge.Failures == 1
	})
	if j := readJudgments(t, d, from.ID).Judgments[0]; j.Promise != 0 || j.State != "" {
		t.Fatalf("a judgment whose second call failed kept answers: %+v", j)
	}
}

func TestThePromiseQuestionGoesToTheModelNamedForIt(t *testing.T) {
	stub := &judgeStub{}
	d, _, fake, from := judgeFixture(t, stub, `, "promiseModel": " d1-3b-promise "`)
	finishJudgedTurn(d, fake, &from, "turn-1", "The parser is fixed. I'm starting the review now.", nil)
	eventually(t, "the judgment", func() bool {
		page := readJudgments(t, d, from.ID)
		return len(page.Judgments) == 1 && !page.Judgments[0].JudgedAt.IsZero()
	})
	asked := stub.asked()
	if len(asked) != 2 || asked[0].model != "d1-3b-promise" || !reflect.DeepEqual(asked[0].questions, []string{"promise"}) || asked[1].model != "d1-3b" {
		t.Fatalf("the judge was asked %+v, want the promise of d1-3b-promise and the rest of d1-3b", asked)
	}
	page := readJudgments(t, d, from.ID)
	if j := page.Judgments[0]; j.Model != "d1-3b" || j.PromiseModel != "d1-3b-promise" || j.Promise != 0.62 || j.State != "continuing" {
		t.Fatalf("judgment = %+v", j)
	}
	if page.Judge == nil || page.Judge.Model != "d1-3b" || page.Judge.PromiseModel != "d1-3b-promise" {
		t.Fatalf("judge = %+v", page.Judge)
	}
}

func TestAPromiseModelThatNamesNoModelKeepsTheJudgeOffAndSaysWhy(t *testing.T) {
	for name, value := range map[string]string{"blank": `" "`, "not a string": `5`, "null": `null`} {
		t.Run(name, func(t *testing.T) {
			stub := &judgeStub{}
			d, _, fake, from := judgeFixture(t, stub, `, "promiseModel": `+value)
			finishJudgedTurn(d, fake, &from, "turn-1", "Done. I'll push it next.", nil)
			page := readJudgments(t, d, from.ID)
			if len(page.Judgments) != 0 || len(stub.asked()) != 0 || page.Judge == nil || !strings.Contains(page.Judge.Error, "promiseModel must name a model") {
				t.Fatalf("promiseModel %s judged %+v with judge %+v", value, page.Judgments, page.Judge)
			}
		})
	}
}

func TestNoTurnIsJudgedUntilTheJudgeIsConfigured(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	d, _, fake, from, _ := daemonFixture(t)
	d.startTurnJudge(t.Context())
	finishJudgedTurn(d, fake, &from, "turn-1", "Done. I'll push it next.", nil)
	if page := readJudgments(t, d, from.ID); len(page.Judgments) != 0 || page.Judge != nil {
		t.Fatalf("an unconfigured judge recorded %+v", page)
	}
}

func TestTheEndingLeavesOutCodeAndAClosingBlockOfLinks(t *testing.T) {
	for reply, want := range map[string]string{
		"Done.\n```go\nsecret := 1":                "Done.",
		"First. Second.\n```sh\nmake\n```\nThird.": "Second. Third.",
		"I pushed it. Next I'll rerun CI.\n\nSources:\n- [PR](https://example.com/1)\n- https://example.com/2": "I pushed it. Next I'll rerun CI.",
	} {
		if got := replyEnding(reply, 2); got != want {
			t.Fatalf("replyEnding(%q) = %q, want %q", reply, got, want)
		}
	}
}

func TestATerminalClaudeTurnKeepsItsHeadlineAndJudgmentWithNoStopHook(t *testing.T) {
	stub := &judgeStub{state: turnDone}
	d, r, fake, _ := judgeFixture(t, stub, "")
	terminal := surface.Session{ID: "terminal", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Status: surface.StatusIdle}
	if err := r.RecordObservedSession(terminal); err != nil {
		t.Fatal(err)
	}
	fake.sessions[terminal.ID] = terminal
	tools := mcpSession(t, mcpServer(t, d), issueMCPToken(t, d, terminal))

	observe := func(observation *surface.TurnObservation) {
		fake.observations[terminal.ID] = observation
		d.observeSession(d.background.ctx, fake, &terminal)
	}
	observe(&surface.TurnObservation{Status: surface.StatusIdle})
	submitPrompt(t, d, terminal.ID, "typed-1", "fix the parser")
	observe(&surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "turn-1"})
	if _, refused := callMCP(t, tools, "agenthail_end_turn", map[string]any{"headline": "Fixed the parser"}); refused {
		t.Fatal("end_turn was refused")
	}
	observe(&surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "turn-1", Reply: &surface.ReplyResult{Text: "Fixed the parser.", Done: true}})

	var judged registry.TurnJudgment
	eventually(t, "the terminal turn's judgment", func() bool {
		for _, j := range readJudgments(t, d, terminal.ID).Judgments {
			if j.TurnID == "turn-1" && !j.JudgedAt.IsZero() {
				judged = j
				return true
			}
		}
		return false
	})
	if judged.Headline != "Fixed the parser" || judged.State != turnDone || !judged.Facts.Typed {
		t.Fatalf("the terminal turn was judged as %+v", judged)
	}
	if end, ok, err := r.CompletedTurnEnd(terminal.ID, "turn-1"); err != nil || !ok || end.Headline != "Fixed the parser" {
		t.Fatalf("the turn's end is %+v ok=%v err=%v", end, ok, err)
	}
	if row := viewRow(t, d, terminal.ID); row.EndTurn == nil || row.EndTurn.Headline != "Fixed the parser" || row.TurnState == nil || row.TurnState.State != turnDone {
		t.Fatalf("the terminal row reads endTurn=%+v turnState=%+v", row.EndTurn, row.TurnState)
	}
}

func fastJudgeRetries(d *Daemon) {
	d.judge.retries = []time.Duration{time.Millisecond, time.Millisecond, time.Millisecond}
}

func TestATurnWhoseJudgmentFailedIsJudgedAgainAndCanStillNeedThePerson(t *testing.T) {
	stub := &judgeStub{failFirst: 2, state: turnWaitingPerson}
	d, _, fake, from := judgeFixture(t, stub, "")
	fastJudgeRetries(d)
	finishJudgedTurn(d, fake, &from, "turn-1", "Should I ship it to everyone, or only the beta group?", nil)
	eventually(t, "the judgment on its third attempt", func() bool {
		judgments := readJudgments(t, d, from.ID).Judgments
		return len(judgments) == 1 && judgments[0].State == turnWaitingPerson
	})
	if j := readJudgments(t, d, from.ID).Judgments[0]; j.Attempts != 3 || j.Error != "" {
		t.Fatalf("judgment = %+v, want the third attempt's answer", j)
	}
	if row := viewRow(t, d, from.ID); row.TurnState == nil || row.TurnState.State != turnWaitingPerson || row.Display.Label != "Needs you" {
		t.Fatalf("a retried judgment that needs the person reads %+v (%+v)", row.Display, row.TurnState)
	}
}

func TestAJudgmentThatKeepsFailingStopsAfterItsLastAttemptAndNeverReadsDone(t *testing.T) {
	stub := &judgeStub{down: true}
	d, _, fake, from := judgeFixture(t, stub, "")
	fastJudgeRetries(d)
	finishJudgedTurn(d, fake, &from, "turn-1", "Should I ship it?", nil)
	eventually(t, "the last attempt", func() bool {
		judgments := readJudgments(t, d, from.ID).Judgments
		return len(judgments) == 1 && judgments[0].Attempts == 4
	})
	time.Sleep(50 * time.Millisecond)
	if calls := len(stub.asked()); calls != 4 {
		t.Fatalf("the judge was asked %d times, want 4 attempts of one call each", calls)
	}
	if row := viewRow(t, d, from.ID); row.TurnState == nil || row.TurnState.State != turnUnjudged || row.Display.Label != "Ended, not checked" {
		t.Fatalf("a turn the judge never answered reads %+v (%+v)", row.Display, row.TurnState)
	}
}

func TestAFailedJudgmentIsNotRetriedOnceANewerTurnEnded(t *testing.T) {
	stub := &judgeStub{failFirst: 1}
	d, _, fake, from := judgeFixture(t, stub, "")
	retry := 2 * time.Second
	d.judge.retries = []time.Duration{retry}
	finishJudgedTurn(d, fake, &from, "turn-1", "Should I ship it?", nil)
	eventually(t, "the failed judgment", func() bool {
		judgments := readJudgments(t, d, from.ID).Judgments
		return len(judgments) == 1 && judgments[0].Error != ""
	})
	failedAt := readJudgments(t, d, from.ID).Judgments[0].JudgedAt
	finishJudgedTurn(d, fake, &from, "turn-2", "Shipped it.", nil)
	eventually(t, "the newer turn's judgment", func() bool {
		for _, j := range readJudgments(t, d, from.ID).Judgments {
			if j.TurnID == "turn-2" && j.State != "" {
				return true
			}
		}
		return false
	})
	time.Sleep(time.Until(failedAt.Add(retry + time.Second)))
	for _, call := range stub.asked()[1:] {
		if call.state["reply"] == "Should I ship it?" {
			t.Fatalf("the older turn was judged again after a newer one ended: %+v", stub.asked())
		}
	}
}

func runTurnJudge(t *testing.T, d *Daemon) func() {
	t.Helper()
	ctx, cancel := context.WithCancel(t.Context())
	d.startTurnJudge(ctx)
	return func() {
		cancel()
		d.judge.workers.Wait()
	}
}

func restartTurnJudge(t *testing.T, d *Daemon, stop func()) {
	t.Helper()
	stop()
	http := d.judge.http
	d.judge = newTurnJudge()
	d.judge.http = http
	fastJudgeRetries(d)
	t.Cleanup(runTurnJudge(t, d))
}

func TestATurnLeftUnjudgedWhenTheDaemonStoppedIsJudgedAtTheNextStart(t *testing.T) {
	stub := &judgeStub{down: true, state: turnWaitingPerson}
	d, _, fake, from := stoppedJudgeFixture(t, stub, "")
	stop := runTurnJudge(t, d)
	d.judge.retries = []time.Duration{time.Hour}
	reply := "I checked both options in detail.\n\nShould I ship it to everyone, or only the beta group?"
	finishJudgedTurn(d, fake, &from, "turn-1", reply, nil)
	eventually(t, "the failed first attempt", func() bool {
		judgments := readJudgments(t, d, from.ID).Judgments
		return len(judgments) == 1 && judgments[0].Error != "" && judgments[0].Attempts == 1
	})

	stub.mu.Lock()
	stub.down = false
	stub.mu.Unlock()
	restartTurnJudge(t, d, stop)
	eventually(t, "the judgment after the restart", func() bool {
		judgments := readJudgments(t, d, from.ID).Judgments
		return len(judgments) == 1 && judgments[0].State == turnWaitingPerson
	})
	if j := readJudgments(t, d, from.ID).Judgments[0]; j.Attempts != 2 || j.Error != "" {
		t.Fatalf("judgment = %+v, want the second attempt's answer", j)
	}
	if last := stub.asked()[len(stub.asked())-1]; last.state["full_reply"] != reply {
		t.Fatalf("the restarted judge was asked %+v, want the whole reply kept from the turn", last)
	}
	if row := viewRow(t, d, from.ID); row.Display.Label != "Needs you" {
		t.Fatalf("a turn judged after a restart reads %+v", row.Display)
	}
}

func TestAJudgmentStillQueuedAtStopIsKeptWithNoAttemptSpent(t *testing.T) {
	stub := &judgeStub{state: turnWaitingPerson}
	d, _, fake, from := stoppedJudgeFixture(t, stub, "")
	finishJudgedTurn(d, fake, &from, "turn-1", "Should I ship it?", nil)
	d.parkTurnJudgments()
	judgments := readJudgments(t, d, from.ID).Judgments
	if len(judgments) != 1 || judgments[0].Error != turnJudgeStopped || judgments[0].Attempts != 0 || len(stub.asked()) != 0 {
		t.Fatalf("a judgment queued at stop was kept as %+v after %d calls", judgments, len(stub.asked()))
	}
	if row := viewRow(t, d, from.ID); row.Display.Label != "Ended, not checked" {
		t.Fatalf("a turn queued at stop reads %+v", row.Display)
	}

	restartTurnJudge(t, d, func() {})
	eventually(t, "the judgment after the restart", func() bool {
		judgments := readJudgments(t, d, from.ID).Judgments
		return len(judgments) == 1 && judgments[0].State == turnWaitingPerson && judgments[0].Attempts == 1
	})
}

func TestARestartDoesNotJudgeATurnANewerOneReplaced(t *testing.T) {
	stub := &judgeStub{failFirst: 1}
	d, _, fake, from := stoppedJudgeFixture(t, stub, "")
	stop := runTurnJudge(t, d)
	d.judge.retries = []time.Duration{time.Hour}
	finishJudgedTurn(d, fake, &from, "turn-1", "Should I ship it?", nil)
	eventually(t, "the failed judgment", func() bool {
		judgments := readJudgments(t, d, from.ID).Judgments
		return len(judgments) == 1 && judgments[0].Error != ""
	})
	finishJudgedTurn(d, fake, &from, "turn-2", "Shipped it.", nil)
	eventually(t, "the newer turn's judgment", func() bool {
		for _, j := range readJudgments(t, d, from.ID).Judgments {
			if j.TurnID == "turn-2" && j.State != "" {
				return true
			}
		}
		return false
	})
	calls := len(stub.asked())
	restartTurnJudge(t, d, stop)
	time.Sleep(200 * time.Millisecond)
	if asked := stub.asked(); len(asked) != calls {
		t.Fatalf("the restart judged a replaced turn again: %+v", asked[calls:])
	}
}

func TestAnAttemptTheStopCutsShortIsKeptWithNoAttemptSpent(t *testing.T) {
	stub := &judgeStub{hold: make(chan struct{})}
	d, _, fake, from := stoppedJudgeFixture(t, stub, "")
	run, stop := context.WithCancel(t.Context())
	d.startTurnJudge(run)
	finishJudgedTurn(d, fake, &from, "turn-1", "Should I ship it?", nil)
	eventually(t, "the attempt in flight", func() bool { return len(stub.asked()) == 1 })
	stop()
	d.background.stop()
	d.parkTurnJudgments()
	judgments, err := d.Registry.UnjudgedTurns(len(d.judge.retries) + 1)
	if err != nil || len(judgments) != 1 || judgments[0].Error != turnJudgeStopped || judgments[0].Attempts != 0 || judgments[0].Reply != "Should I ship it?" {
		t.Fatalf("an attempt the stop cut short was kept as %+v (%v)", judgments, err)
	}
	if health := d.turnJudgeHealth(); health.Failures != 0 {
		t.Fatalf("a stop counted as a judge failure: %+v", health)
	}
}

func TestAnOldFailedJudgmentIsJudgedOnItsEndingWithoutNotifying(t *testing.T) {
	stub := &judgeStub{state: turnWaitingPerson}
	d, r, _, from := stoppedJudgeFixture(t, stub, "")
	to := surface.Session{ID: "fresh", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexAppServer, Status: surface.StatusIdle}
	if err := r.RecordObservedSession(to); err != nil {
		t.Fatal(err)
	}
	failed := map[string]time.Time{from.ID: time.Now().Add(-2 * time.Hour), to.ID: time.Now()}
	for sessionID, ended := range failed {
		if err := r.SaveRuntimeState(sessionID, surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "turn-1"}); err != nil {
			t.Fatal(err)
		}
		if err := r.RecordTurnJudgment(registry.TurnJudgment{SessionID: sessionID, TurnID: "turn-1", EndedAt: ended, Ending: "Should I ship it to everyone?", Error: "context deadline exceeded", Attempts: 1}); err != nil {
			t.Fatal(err)
		}
	}
	d.startTurnJudge(t.Context())
	judged := func(sessionID string) registry.TurnJudgment {
		judgments := readJudgments(t, d, sessionID).Judgments
		if len(judgments) != 1 {
			t.Fatalf("%s has judgments %+v", sessionID, judgments)
		}
		return judgments[0]
	}
	eventually(t, "both turns judged", func() bool {
		return judged(from.ID).State == turnWaitingPerson && judged(to.ID).State == turnWaitingPerson
	})
	for _, call := range stub.asked() {
		if call.state["reply"] != "Should I ship it to everyone?" || call.state["full_reply"] != "" && call.state["full_reply"] != "Should I ship it to everyone?" {
			t.Fatalf("a row with no kept reply was asked %+v, want its ending", call)
		}
	}
	eventually(t, "the fresh turn's push", func() bool { return !judged(to.ID).PushedAt.IsZero() })
	if old := judged(from.ID); !old.PushedAt.IsZero() || old.Attempts != 2 {
		t.Fatalf("the turn that ended two hours ago was judged as %+v, want it recorded without a push", old)
	}
	if row := viewRow(t, d, from.ID); row.TurnState == nil || row.TurnState.State != turnWaitingPerson {
		t.Fatalf("the old turn reads %+v", row.TurnState)
	}
}

func TestAStartupPassOverTurnsLeftUnjudgedTellsNoAgentItsQuestionReachedNoOne(t *testing.T) {
	for _, tc := range []struct {
		name  string
		ended time.Duration
	}{
		{"a turn that just ended", 0},
		{"a turn from last week", 7 * 24 * time.Hour},
	} {
		t.Run(tc.name, func(t *testing.T) {
			stub := &judgeStub{state: turnWaitingPerson, needs: 0.9}
			d, r, fake, from := stoppedJudgeFixture(t, stub, "")
			pushes := newPushRecorder(t, r)
			runTurn(t, d, fake, &from, "turn-1", "Release notes drafted", "Release notes are drafted. Should they go out tonight?")
			d.background.wait()
			d.parkTurnJudgments()
			if tc.ended > 0 {
				parked := readJudgments(t, d, from.ID).Judgments
				if len(parked) != 1 {
					t.Fatalf("parked judgments %+v", parked)
				}
				old := parked[0]
				old.EndedAt, old.Reply = time.Now().Add(-tc.ended), "Release notes are drafted. Should they go out tonight?"
				if err := r.RecordTurnJudgment(old); err != nil {
					t.Fatal(err)
				}
			}

			restartTurnJudge(t, d, func() {})
			eventually(t, "the judgment after the restart", func() bool {
				judgments := readJudgments(t, d, from.ID).Judgments
				return len(judgments) == 1 && judgments[0].State == turnWaitingPerson
			})
			d.background.wait()
			rows, err := r.ListQueue(true, nil)
			if err != nil {
				t.Fatal(err)
			}
			for _, row := range rows {
				if row.SessionID == from.ID && strings.Contains(row.Message, "no one was asked") {
					t.Fatalf("a startup pass told the agent %q", row.Message)
				}
			}
			if n := pushes.count(turnNeedsYouEvent); n != 0 {
				t.Fatalf("a startup pass pushed Needs you %d times", n)
			}
		})
	}
}
