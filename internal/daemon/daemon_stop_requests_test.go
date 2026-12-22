package daemon

import (
	"context"
	"net"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/httpdrain"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/testkit"
)

type stoppableDaemon struct {
	d       *Daemon
	server  *httptest.Server
	atClose func()
	signal  context.CancelFunc
	stopped chan struct{}
}

func runStoppable(t *testing.T, d *Daemon) *stoppableDaemon {
	t.Helper()
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	dashboard := newDashboardServer("", dashboardTestToken)
	dashboard.server = httpdrain.New(&http.Server{Handler: d.dashboardHandler(dashboard), BaseContext: func(net.Listener) context.Context { return dashboard.ctx }})
	go dashboard.server.Serve(listener)
	ctx, cancel := context.WithCancel(context.Background())
	s := &stoppableDaemon{d: d, server: &httptest.Server{URL: "http://" + listener.Addr().String()}, atClose: func() {}, signal: cancel, stopped: make(chan struct{})}
	go func() {
		defer close(s.stopped)
		_ = d.run(ctx, func(*stopSteps) {
			s.atClose()
			d.logHeld(dashboard.shutdown())
		})
	}()
	t.Cleanup(func() {
		cancel()
		<-s.stopped
	})
	return s
}

func (s *stoppableDaemon) awaitStop(t *testing.T) {
	t.Helper()
	select {
	case <-s.stopped:
	case <-time.After(20 * time.Second):
		t.Fatal("the daemon did not stop")
	}
}

func TestAnAgentThatWaitsAgainAtOnceGetsOneEarlyAnswerPerRestart(t *testing.T) {
	f := newTaskFixture(t)
	running := runStoppable(t, f.d)
	session := mcpSession(t, running.server, f.parentToken)
	var early atomic.Int32
	open, ended := make(chan struct{}, 8), make(chan struct{})
	f.d.taskWaitRead = func() {
		select {
		case open <- struct{}{}:
		default:
		}
	}
	args := map[string]any{"tasks": []string{f.session.ID}, "timeoutSec": 60}
	go func() {
		defer close(ended)
		for {
			result, err := session.CallTool(t.Context(), callParams("agenthail_wait", args))
			if err != nil {
				return
			}
			early.Add(1)
			answer, _ := result.StructuredContent.(map[string]any)
			if cursor, ok := answer["cursor"].(string); !ok || result.IsError {
				t.Errorf("the early answer carries no cursor: %+v", result)
			} else {
				args["cursor"] = cursor
			}
		}
	}()
	<-open
	running.atClose = func() {
		time.Sleep(200 * time.Millisecond)
		if n := early.Load(); n != 0 {
			t.Errorf("the wait returned %d times while the daemon still took calls", n)
		}
	}
	running.signal()
	running.awaitStop(t)
	<-ended
	if n := early.Load(); n != 1 {
		t.Fatalf("the agent got %d early answers, want 1", n)
	}
}

func TestACreateInFlightAtTheStopFinishesAndIsAnsweredOnce(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	d, r, fake, parent, _ := daemonFixture(t)
	logged := captureLog(d)
	started := make(chan struct{})
	fake.startHook = func() {
		close(started)
		time.Sleep(3 * time.Second)
	}
	token := issueMCPToken(t, d, parent)
	running := runStoppable(t, d)
	session := mcpSession(t, running.server, token)
	answered := make(chan map[string]any, 1)
	go func() {
		out, refused := callMCP(t, session, "agenthail_create", map[string]any{"surface": "codex", "cwd": t.TempDir(), "message": "do the thing", "task": true, "clientRequestId": "c1"})
		if refused {
			t.Errorf("the create was refused: %v", out)
		}
		answered <- out
	}()
	<-started
	running.signal()
	running.awaitStop(t)
	select {
	case out := <-answered:
		if out["taskId"] == nil {
			t.Fatalf("answer=%v", out)
		}
		child := out["session"].(map[string]any)["id"].(string)
		if _, found, err := r.TaskForChild(child); err != nil || !found {
			t.Fatalf("the created task was not stored: found=%v err=%v", found, err)
		}
	case <-time.After(time.Second):
		t.Fatal("the create was never answered")
	}
	if len(fake.startOptions) != 1 {
		t.Fatalf("the create started %d sessions", len(fake.startOptions))
	}
	if !strings.Contains(logged.String(), "session-create held the close for") {
		t.Fatalf("the log does not name the call that held the stop:\n%s", logged)
	}
}

func TestWhatIsAcceptedAfterTheLoopsStopIsSentOrKeptForTheNextStart(t *testing.T) {
	stub := &judgeStub{state: turnWaitingPerson}
	d, r, fake, from := stoppedJudgeFixture(t, stub, "")
	pushes := newPushRecorder(t, r)
	running := runStoppable(t, d)
	running.atClose = func() {
		d.announceAsk(registry.Ask{ID: "ask-late", SessionID: from.ID, Title: "Ship it?", RoutedTo: registry.AskToPerson, CreatedAt: time.Now()})
		d.turnJudgmentQueued(from.ID, "turn-0")
		d.scheduleTurnPush(from.ID, "turn-0", turnCompletedNotice{desktop: "done", mobile: "done", outcome: turnOutcomeFinished})
		finishJudgedTurn(d, fake, &from, "turn-1", "Should I ship it?", nil)
	}
	running.signal()
	running.awaitStop(t)
	if n := pushes.count("ask.opened"); n != 1 {
		t.Errorf("the ask was pushed %d times", n)
	}
	judgments, err := r.UnjudgedTurns(len(d.judge.retries) + 1)
	if err != nil || len(judgments) != 1 || judgments[0].TurnID != "turn-1" || judgments[0].Error != turnJudgeStopped || judgments[0].Attempts != 0 {
		t.Errorf("the judgment was kept as %+v (%v)", judgments, err)
	}
	if n := pushes.count("turn.completed"); n == 0 {
		t.Error("the turn's push was dropped")
	}
}

func TestANotificationStillGoingOutAtTheStopIsWaitedForWhileTheDaemonAnswers(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	d, r, _, from, _ := daemonFixture(t)
	pushes := newPushRecorder(t, r)
	stall := make(chan struct{})
	pushes.stall = stall
	running := runStoppable(t, d)
	d.announceAsk(registry.Ask{ID: "ask-slow", SessionID: from.ID, Title: "Ship it?", RoutedTo: registry.AskToPerson, CreatedAt: time.Now()})
	testkit.Eventually(t, "the push to reach its relay", 10*time.Second, func() bool { return pushes.count("ask.opened") == 1 })
	closing := make(chan struct{})
	running.atClose = func() { close(closing) }
	running.signal()
	select {
	case <-closing:
		t.Error("the servers closed while a notification was still going out")
	case <-time.After(300 * time.Millisecond):
	}
	close(stall)
	running.awaitStop(t)
}

func TestANotificationThatOutlastsItsGraceIsCutBeforeTheServersClose(t *testing.T) {
	defer func(grace time.Duration) { deliveryGrace = grace }(deliveryGrace)
	deliveryGrace = 200 * time.Millisecond
	t.Setenv("HOME", t.TempDir())
	d, _, _, _, _ := daemonFixture(t)
	running := runStoppable(t, d)
	var going context.Context
	d.background.deliver(func(ctx context.Context) {
		going = ctx
		<-ctx.Done()
	})
	running.atClose = func() {
		d.background.wait()
		if going.Err() == nil {
			t.Error("the servers closed with the notification still going out")
		}
		sent := make(chan error, 1)
		d.background.deliver(func(ctx context.Context) { sent <- ctx.Err() })
		if err := <-sent; err != nil {
			t.Errorf("a notification accepted while the servers close began canceled: %v", err)
		}
	}
	running.signal()
	running.awaitStop(t)
}
