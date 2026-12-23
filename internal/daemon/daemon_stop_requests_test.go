package daemon

import (
	"context"
	"fmt"
	"net"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/modelcontextprotocol/go-sdk/mcp"
	"github.com/zm2231/agenthail/internal/daemonctl"
	"github.com/zm2231/agenthail/internal/httpdrain"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/testkit"
)

type stoppableDaemon struct {
	d       *Daemon
	server  *httptest.Server
	atClose func()
	sockets []func(time.Duration)
	dash    *dashboardServer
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
	s := &stoppableDaemon{d: d, server: &httptest.Server{URL: "http://" + listener.Addr().String()}, atClose: func() {}, signal: cancel, stopped: make(chan struct{}), dash: dashboard}
	go func() {
		defer close(s.stopped)
		_ = d.run(ctx, func(stop *stopSteps) {
			s.atClose()
			servers := append(s.sockets, func(grace time.Duration) { d.logHeld(dashboard.shutdown(grace)) })
			stop.do("servers", serversBy, func(grace time.Duration) { together(grace, servers...) })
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
	started, finish := make(chan struct{}), make(chan struct{})
	fake.startHook = func() {
		close(started)
		<-finish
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
	running.atClose = func() { time.AfterFunc(200*time.Millisecond, func() { close(finish) }) }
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
}

// launchdExit is how long launchd leaves a daemon whose plist sets no ExitTimeOut.
const launchdExit = 5 * time.Second

func (s *stoppableDaemon) stopWithin(t *testing.T, limit time.Duration) {
	t.Helper()
	began := time.Now()
	s.signal()
	s.awaitStop(t)
	if took := time.Since(began); took >= limit {
		t.Fatalf("the stop took %s; want under %s", took, limit)
	}
}

type listenCounter struct {
	next   http.RoundTripper
	opened atomic.Int32
}

func (c *listenCounter) RoundTrip(r *http.Request) (*http.Response, error) {
	response, err := c.next.RoundTrip(r)
	if err == nil && response.StatusCode == http.StatusOK && r.Header.Get("Mcp-Method") == "subscriptions/listen" {
		c.opened.Add(1)
	}
	return response, err
}

func openListens(t *testing.T, endpoint string, transport http.RoundTripper, count int32) {
	t.Helper()
	listens := &listenCounter{next: transport}
	for range count {
		options := &mcp.ClientOptions{ToolListChangedHandler: func(context.Context, *mcp.ToolListChangedRequest) {}}
		session, err := mcp.NewClient(&mcp.Implementation{Name: "test", Version: "1"}, options).Connect(t.Context(), &mcp.StreamableClientTransport{Endpoint: endpoint, HTTPClient: &http.Client{Transport: listens}, MaxRetries: -1}, nil)
		if err != nil {
			t.Fatal(err)
		}
		t.Cleanup(func() { session.Close() })
	}
	testkit.Eventually(t, "every listen to be accepted", 10*time.Second, func() bool { return listens.opened.Load() == count })
}

func runWithListens(t *testing.T) (*stoppableDaemon, *daemonSurface, string, *lockedLog) {
	t.Helper()
	shortSocketHome(t)
	d, _, fake, parent, _ := daemonFixture(t)
	logged := captureLog(d)
	token := issueMCPToken(t, d, parent)
	d.Surfaces = append(d.Surfaces, processOwner{daemonSurface: fake, pid: os.Getppid(), id: parent.ID})
	stopSocket, err := d.startMCPSocket()
	if err != nil {
		t.Fatal(err)
	}
	running := runStoppable(t, d)
	running.sockets = append(running.sockets, stopSocket)
	openListens(t, running.server.URL+"/mcp", bearerTransport{token: token}, 4)
	openListens(t, "http://agenthail/mcp", &http.Transport{DialContext: func(ctx context.Context, _, _ string) (net.Conn, error) {
		return (&net.Dialer{}).DialContext(ctx, "unix", daemonctl.MCPSocketPath())
	}}, 4)
	return running, fake, token, logged
}

func TestOpenToolListSubscriptionsDoNotHoldTheStop(t *testing.T) {
	running, _, _, logged := runWithListens(t)
	running.stopWithin(t, 2*time.Second)
	if strings.Contains(logged.String(), "held the close") {
		t.Fatalf("a subscription held the close:\n%s", logged)
	}
}

func TestTheStopEndsBeforeLaunchdWouldKillItWhateverIsStillRunning(t *testing.T) {
	running, fake, token, logged := runWithListens(t)
	started, release := make(chan struct{}), make(chan struct{})
	defer close(release)
	fake.startHook = func() {
		close(started)
		<-release
	}
	session := mcpSession(t, running.server, token)
	go session.CallTool(t.Context(), callParams("agenthail_create", map[string]any{"surface": "codex", "cwd": t.TempDir(), "message": "do the thing"}))
	<-started
	running.d.background.deliver(func(ctx context.Context) { <-ctx.Done() })
	running.d.background.start(func(context.Context) { <-release })
	running.dash.goWork(func(context.Context) { <-release })
	running.stopWithin(t, launchdExit-250*time.Millisecond)
	if log := logged.String(); !strings.Contains(log, "session-create held the close for") || !strings.Contains(log, "stopped ") {
		t.Fatalf("the log does not name what was cut and that the stop ended:\n%s", log)
	}
}

func TestAHookWaitingForAnAnswerDoesNotHoldTheStop(t *testing.T) {
	q := newClaudeQuestion(t)
	d := newTestDaemon(t, q.store, []surface.Surface{q.claude})
	d.pollInterval = 10 * time.Millisecond
	running := runStoppable(t, d)
	testkit.Eventually(t, "the question to be announced", 5*time.Second, func() bool { return q.pushes.count("session.waiting") == 1 })
	dropped := make(chan error, 1)
	go func() {
		request, _ := http.NewRequest(http.MethodPost, running.server.URL+"/api/v1/claude/permission-request", strings.NewReader(fmt.Sprintf(`{"pid":%d,"prompt":{"session_id":"conversation-question","tool_name":"AskUserQuestion","tool_input":%s}}`, q.process.PID, pickABranch)))
		request.Header.Set("Authorization", "Bearer "+dashboardTestToken)
		response, err := http.DefaultClient.Do(request)
		if err == nil {
			response.Body.Close()
			err = fmt.Errorf("answered %d", response.StatusCode)
		} else {
			err = nil
		}
		dropped <- err
	}()
	testkit.Eventually(t, "the hook to hold the question", 5*time.Second, func() bool { return q.pushes.count("session.waiting") == 2 })
	running.stopWithin(t, 2*time.Second)
	if err := <-dropped; err != nil {
		t.Fatalf("the hook was told its prompt is settled: %v", err)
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
