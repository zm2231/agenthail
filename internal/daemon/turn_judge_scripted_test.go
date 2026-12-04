package daemon

import (
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

type transcriptEntrypoints struct {
	*daemonSurface
	entrypoints map[string]string
}

func (s transcriptEntrypoints) UnseenConversations(func(string) bool) []surface.Session { return nil }

func (s transcriptEntrypoints) ConversationEntrypoint(transcript string) string {
	return s.entrypoints[transcript]
}

func TestAScriptedSDKRunEndingOnAQuestionNeverWaits(t *testing.T) {
	stub := &judgeStub{state: turnWaitingPerson}
	d, r, fake, _ := judgeFixture(t, stub, "")
	adapter := transcriptEntrypoints{daemonSurface: fake, entrypoints: map[string]string{"/runs/exited.jsonl": "sdk-ts"}}
	sessions := []surface.Session{
		{ID: "reader-run", Status: surface.StatusIdle, RuntimeKind: surface.RuntimeClaudeCLI, Entrypoint: "sdk-ts"},
		{ID: "print-run", Status: surface.StatusIdle, RuntimeKind: surface.RuntimeClaudeCLI, Entrypoint: "sdk-cli"},
		{ID: "exited-run", Status: surface.StatusIdle, RuntimeKind: surface.RuntimeClaudeCLI, Transcript: "/runs/exited.jsonl"},
		{ID: "started-here", Status: surface.StatusIdle, RuntimeKind: surface.RuntimeClaudeCLI, Entrypoint: "sdk-ts"},
		{ID: "hosted", Status: surface.StatusIdle, RuntimeKind: surface.RuntimeClaudeHost, Entrypoint: "sdk-ts"},
		{ID: "background-agent", Status: surface.StatusOffline, RuntimeKind: surface.RuntimeClaudeBackground, Entrypoint: "sdk-ts", Ended: true},
		{ID: "terminal", Status: surface.StatusIdle, RuntimeKind: surface.RuntimeClaudeCLI, Entrypoint: "cli"},
	}
	for i := range sessions {
		session := &sessions[i]
		session.Surface = surface.KindClaude
		if err := r.RecordObservedSession(*session); err != nil {
			t.Fatal(err)
		}
		fake.sessions[session.ID] = *session
	}
	if err := r.RecordSessionOrigin(registry.OriginOf("started-here", "")); err != nil {
		t.Fatal(err)
	}
	reply := `{"verdict":"keep reading","next":"Should I read the next paragraph?"}`
	for i := range sessions {
		for _, observation := range []*surface.TurnObservation{
			{Status: surface.StatusIdle},
			{Status: surface.StatusBusy, ActiveTurnID: "turn-1"},
			{Status: surface.StatusIdle, CompletedTurnID: "turn-1", Reply: &surface.ReplyResult{Text: reply, Done: true}},
		} {
			fake.observations[sessions[i].ID] = observation
			d.observeSession(d.background.ctx, adapter, &sessions[i])
		}
	}

	waits := map[string]bool{"started-here": true, "hosted": true, "background-agent": true, "terminal": true}
	for id := range waits {
		eventually(t, id+"'s judgment", func() bool {
			judgments := readJudgments(t, d, id).Judgments
			return len(judgments) == 1 && !judgments[0].JudgedAt.IsZero()
		})
	}
	for _, session := range sessions {
		if session.Entrypoint != "sdk-cli" {
			row := viewRow(t, d, session.ID)
			waiting := row.TurnState != nil && row.TurnState.State == turnWaitingPerson
			if waiting != waits[session.ID] {
				t.Errorf("%s waits on the person = %v, want %v (turn state %+v)", session.ID, waiting, waits[session.ID], row.TurnState)
			}
		}
		if judged := len(readJudgments(t, d, session.ID).Judgments); !waits[session.ID] && judged != 0 {
			t.Errorf("%s, a scripted run, was judged %d times", session.ID, judged)
		}
	}
	if asked := len(stub.asked()); asked != 2*len(waits) {
		t.Fatalf("the judge was asked %d times, want two calls for each of the %d conversations only", asked, len(waits))
	}
}

func TestAScriptedRunsJudgmentsLeaveOnceItsEntrypointIsKnown(t *testing.T) {
	stub := &judgeStub{state: turnWaitingPerson}
	d, r, fake, _ := judgeFixture(t, stub, "")
	run := surface.Session{ID: "reader-run", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Status: surface.StatusIdle}
	if err := r.RecordObservedSession(run); err != nil {
		t.Fatal(err)
	}
	fake.sessions[run.ID] = run
	finishJudgedTurn(d, fake, &run, "turn-1", "Should I read the next paragraph?", nil)
	eventually(t, "the judgment of a run whose entrypoint is not known yet", func() bool {
		judgments := readJudgments(t, d, run.ID).Judgments
		return len(judgments) == 1 && !judgments[0].JudgedAt.IsZero()
	})
	if row := viewRow(t, d, run.ID); row.TurnState == nil || row.TurnState.State != turnWaitingPerson {
		t.Fatalf("before its entrypoint is known the run reads %+v", row.TurnState)
	}

	if err := r.RecordEntrypoints(map[string]string{run.ID: "sdk-ts"}); err != nil {
		t.Fatal(err)
	}
	if judgments := readJudgments(t, d, run.ID).Judgments; len(judgments) != 0 {
		t.Fatalf("a scripted run kept its judgments %+v", judgments)
	}
	if row := viewRow(t, d, run.ID); row.TurnState != nil && row.TurnState.State == turnWaitingPerson {
		t.Fatalf("a scripted run still waits on the person: %+v", row.TurnState)
	}
}

func TestAScriptedRunStoppedOnAPromptOpensNoAsk(t *testing.T) {
	d, r, fake, _, _ := daemonFixture(t)
	sessions := []surface.Session{
		{ID: "reader-run", RuntimeKind: surface.RuntimeClaudeCLI, Entrypoint: "sdk-ts"},
		{ID: "hosted", RuntimeKind: surface.RuntimeClaudeHost, Entrypoint: "sdk-ts"},
		{ID: "background-agent", RuntimeKind: surface.RuntimeClaudeBackground, Entrypoint: "sdk-ts"},
	}
	for i := range sessions {
		session := &sessions[i]
		session.Surface, session.Status = surface.KindClaude, surface.StatusBusy
		if err := r.RecordObservedSession(*session); err != nil {
			t.Fatal(err)
		}
		fake.sessions[session.ID] = *session
		fake.observations[session.ID] = &surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "turn-1", WaitingOn: &surface.Waiting{Kind: surface.WaitingQuestion, ID: session.ID + ":question"}}
		d.observeSession(d.background.ctx, fake, session)
	}
	for _, session := range sessions {
		asks, err := r.SessionAsks(session.ID)
		if err != nil {
			t.Fatal(err)
		}
		if scripted := session.ID == "reader-run"; scripted != (len(asks) == 0) {
			t.Errorf("%s opened asks %+v", session.ID, asks)
		}
	}
}

func TestAListedScriptedRunThatStoppedOrHitALimitIsNotInNeedsYou(t *testing.T) {
	d, r, fake, _, _ := daemonFixture(t)
	stop := &surface.TurnStop{TurnID: "turn-1", At: time.Now(), Reason: "the provider failed"}
	limit := &surface.UsageLimit{ResetsAt: time.Now().Add(time.Hour)}
	prompt := &surface.Waiting{Kind: surface.WaitingApproval, ID: "prompt-1"}
	sessions := []surface.Session{
		{ID: "stopped-run", RuntimeKind: surface.RuntimeClaudeCLI, Entrypoint: "sdk-ts", Status: surface.StatusIdle, TurnStop: stop},
		{ID: "limited-run", RuntimeKind: surface.RuntimeClaudeCLI, Entrypoint: "sdk-ts", Status: surface.StatusIdle, UsageLimit: limit},
		{ID: "prompted-run", RuntimeKind: surface.RuntimeClaudeCLI, Entrypoint: "sdk-ts", Status: surface.StatusBusy, WaitingOn: prompt},
		{ID: "stopped-host", RuntimeKind: surface.RuntimeClaudeHost, Entrypoint: "sdk-ts", Status: surface.StatusIdle, TurnStop: stop},
	}
	for _, session := range sessions {
		session.Surface = surface.KindClaude
		if err := r.RecordObservedSession(session); err != nil {
			t.Fatal(err)
		}
		fake.sessions[session.ID] = session
		fake.observations[session.ID] = &surface.TurnObservation{Status: session.Status, ActiveTurnID: "turn-1", WaitingOn: session.WaitingOn}
	}
	for _, session := range sessions {
		row := viewRow(t, d, session.ID)
		if host := session.ID == "stopped-host"; host != (row.Attention != nil) {
			t.Errorf("%s needs the person: attention %+v, display %+v", session.ID, row.Attention, row.Display)
		}
	}
}

func TestTheLeadIsNotToldOfAStoppedScriptedRun(t *testing.T) {
	f := stoppedTurnFixture(t)
	run := surface.Session{ID: "reader-run", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Entrypoint: "sdk-ts", Cwd: f.project.dir, Status: surface.StatusIdle}
	if err := f.r.RecordObservedSession(run); err != nil {
		t.Fatal(err)
	}
	f.fake.sessions[run.ID] = run
	stop := &surface.TurnStop{TurnID: "turn-1", At: time.Now(), Reason: "Claude API error: overloaded"}
	for _, session := range []*surface.Session{&run, &f.session} {
		f.fake.observations[session.ID] = &surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "turn-1"}
		f.d.observeSession(t.Context(), f.fake, session)
		f.fake.observations[session.ID] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "turn-1", Reply: &surface.ReplyResult{Done: true, Error: "failed"}, TurnStop: stop}
		f.d.observeSession(t.Context(), f.fake, session)
	}
	queued := leadQueue(t, f.r)
	if len(queued) != 1 || !strings.Contains(queued[0], f.d.resolveDisplay(f.session.ID)) {
		t.Fatalf("lead queue = %q, want one notice, for the worker only", queued)
	}
}

func TestAScriptedRunStoppedByAUsageLimitIsNotHeldForResume(t *testing.T) {
	f := newLimitFixture(t, "reader-run", "worker")
	if err := f.r.RecordEntrypoints(map[string]string{"reader-run": "sdk-ts", "worker": "cli"}); err != nil {
		t.Fatal(err)
	}
	refusedAt := time.Now().Add(-time.Hour).Truncate(time.Second)
	for _, id := range []string{"reader-run", "worker"} {
		f.refused(id, "/roots/work", "u1", refusedAt, refusedAt.Add(2*time.Hour))
	}
	f.pass(refusedAt.Add(time.Minute))
	if state := f.state("reader-run"); state != "" {
		t.Fatalf("the scripted run was held for resume: %q", state)
	}
	if state := f.state("worker"); state != registry.LimitResumeWaiting {
		t.Fatalf("the terminal session's stop is %q, want waiting", state)
	}
	if row := viewRow(t, f.d, "reader-run"); row.LimitResume != nil || row.Attention != nil {
		t.Fatalf("the scripted run reads limitResume=%+v attention=%+v", row.LimitResume, row.Attention)
	}
}

func TestAScriptedRunReadBackFromTheRegistryIsNotJudged(t *testing.T) {
	d, r, fake, _ := stoppedJudgeFixture(t, &judgeStub{state: turnWaitingPerson}, "")
	for _, listed := range []surface.Session{
		{ID: "reader-run", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Status: surface.StatusBusy, Entrypoint: "sdk-ts"},
		{ID: "terminal", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Status: surface.StatusBusy, Entrypoint: "cli"},
	} {
		if err := r.RecordObservedSession(listed); err != nil {
			t.Fatal(err)
		}
		run, err := r.Session(listed.ID)
		if err != nil {
			t.Fatal(err)
		}
		fake.sessions[run.ID] = *run
		finishJudgedTurn(d, fake, run, "turn-1", `{"answered": "partly", "next": "Who signed it?"}`, nil)
	}
	var queued []string
	for len(d.judge.jobs) > 0 {
		queued = append(queued, (<-d.judge.jobs).judgment.SessionID)
	}
	if len(queued) != 1 || queued[0] != "terminal" {
		t.Fatalf("turns queued for the judge: %v; want only the terminal session's", queued)
	}
}
