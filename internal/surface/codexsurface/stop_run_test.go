package codexsurface

import (
	"context"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/tidwall/gjson"
	"github.com/zm2231/agenthail/internal/codextest"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/surfacetest"
	"github.com/zm2231/agenthail/internal/testkit"
)

func TestStopRunInterruptsAManagedThreadAndDropsAgenthailsSubscriptions(t *testing.T) {
	fake := startManagedCodex(t, nil)
	fake.AddThread(codextest.Thread{ID: managedThreadID, Originator: "agenthail", Source: "agenthail", Turns: []codextest.Turn{{ID: "turn-1", Status: "inProgress"}}})
	fake.Load(managedThreadID)
	codex := isolatedManagedRuntime(t)
	ctx := context.Background()
	session, err := codex.Resolve(ctx, managedThreadID)
	if err != nil {
		t.Fatal(err)
	}
	follower, err := codex.dialManaged(ctx)
	if err != nil {
		t.Fatal(err)
	}
	defer follower.Close()
	if !codex.subscribeManagedThread(ctx, follower, managedThreadID) || fake.Subscribers(managedThreadID) == 0 {
		t.Fatalf("subscribers=%d, want a follower before the stop", fake.Subscribers(managedThreadID))
	}
	run, err := codex.StopRun(ctx, session)
	if err != nil || !run.Stopped {
		t.Fatalf("run=%+v err=%v", run, err)
	}
	interrupts := fake.Calls("turn/interrupt")
	if len(interrupts) != 1 || interrupts[0]["turnId"] != "turn-1" {
		t.Fatalf("interrupts=%v, want turn-1 interrupted", interrupts)
	}
	if n := fake.Subscribers(managedThreadID); n != 0 {
		t.Fatalf("subscribers=%d after the stop, want none so Codex can unload the thread", n)
	}
	if !fake.Loaded(managedThreadID) {
		t.Fatal("thread unloaded at its last unsubscribe, want it kept loaded as Codex does")
	}
	if run, err := codex.StopRun(ctx, session); err != nil || run != (surface.RunStop{}) || len(fake.Calls("turn/interrupt")) != 1 {
		t.Fatalf("second stop run=%+v err=%v interrupts=%v, want nothing left to stop", run, err, fake.Calls("turn/interrupt"))
	}
}

func TestStopRunNamesBackgroundTerminalsCodexStillRunsAfterTheClean(t *testing.T) {
	wait := codexTerminalsCleanWait
	codexTerminalsCleanWait = 300 * time.Millisecond
	t.Cleanup(func() { codexTerminalsCleanWait = wait })
	var running atomic.Bool
	running.Store(true)
	fake := startManagedCodex(t, func(method string, _ map[string]any) map[string]any {
		if method == codexTerminalsCleanMethod {
			return map[string]any{}
		}
		return terminalsReply(&running)(method, nil)
	})
	fake.AddThread(codextest.Thread{ID: managedThreadID, Originator: "agenthail", Source: "agenthail"})
	fake.Load(managedThreadID)
	codex := isolatedManagedRuntime(t)
	run, err := codex.StopRun(context.Background(), &surface.Session{ID: managedThreadID})
	if err != nil {
		t.Fatal(err)
	}
	if run.Stopped || run.NotStopped == "" {
		t.Fatalf("run=%+v, want the terminal Codex still lists named as left running", run)
	}
	if cleans := fake.Calls(codexTerminalsCleanMethod); len(cleans) != 1 || cleans[0]["threadId"] != managedThreadID {
		t.Fatalf("cleans=%v, want one clean of the thread", cleans)
	}
}

func TestAWatchSubscribeQueuedBehindAStopLeavesNoSubscriptionOnTheThread(t *testing.T) {
	fastTerminalPolls(t)
	stopping, proceed := make(chan struct{}), make(chan struct{})
	var interrupted atomic.Bool
	var once sync.Once
	daemon := startManagedCodex(t, func(method string, _ map[string]any) map[string]any {
		if method == "turn/interrupt" {
			interrupted.Store(true)
		}
		if method == "thread/unsubscribe" && interrupted.Load() {
			once.Do(func() { close(stopping); <-proceed })
		}
		return nil
	})
	daemon.AddThread(runningThread(managedThreadID))
	daemon.Load(managedThreadID)
	daemon.HoldElsewhere(managedThreadID, true)
	codex := watchedCodex(t, managedThreadID)
	done := make(chan error, 1)
	go func() {
		_, err := codex.StopRun(context.Background(), &surface.Session{ID: managedThreadID})
		done <- err
	}()
	<-stopping
	resumes := resumesOf(daemon, managedThreadID)
	daemon.Notify("thread/status/changed", map[string]any{"threadId": managedThreadID, "status": waitingStatus("waitingOnApproval")})
	time.Sleep(200 * time.Millisecond)
	daemon.Notify("thread/status/changed", map[string]any{"threadId": managedThreadID, "status": map[string]any{"type": "idle"}})
	close(proceed)
	if err := <-done; err != nil {
		t.Fatal(err)
	}
	testkit.Eventually(t, "the queued watch to subscribe after the stop", 5*time.Second, func() bool {
		return resumesOf(daemon, managedThreadID) > resumes
	})
	testkit.Eventually(t, "no Agenthail subscription left on the stopped thread", 5*time.Second, func() bool {
		return daemon.Subscribers(managedThreadID) == 0
	})
}

func TestStopRunPausesTheGoalAndInterruptsTheTurnOfAThreadTheCodexAppHasLoaded(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	t.Setenv("CODEX_HOME", t.TempDir())
	bridge := startDesktopBridge(t, func(method string) string {
		switch method {
		case "thread/loaded/list":
			return `{"result":{"data":["desktop-worker"]}}`
		case "thread/goal/get":
			return `{"result":{"goal":{"objective":"ship it","status":"active"}}}`
		case "thread/goal/set":
			return `{"result":{"goal":{"objective":"ship it","status":"paused"}}}`
		case "thread/turns/list":
			return `{"result":{"data":[{"id":"desktop-turn","status":"inProgress"}]}}`
		case "turn/interrupt", codexTerminalsMethod:
			return `{"result":{}}`
		}
		return ""
	})
	codex := surfacetest.InDaemon(NewCodex(bridge.URL))
	run, err := codex.StopRun(context.Background(), &surface.Session{ID: "desktop-worker", Surface: surface.KindCodex})
	if err != nil {
		t.Fatal(err)
	}
	if run != (surface.RunStop{Stopped: true, GoalPaused: true}) {
		t.Fatalf("run=%+v, want the app's turn stopped and its goal paused", run)
	}
	methods := bridge.Methods()
	pause, interrupt := slices.Index(methods, "thread/goal/set"), slices.Index(methods, "turn/interrupt")
	if pause < 0 || interrupt < 0 || pause > interrupt {
		t.Fatalf("methods=%v, want the goal paused before the turn is interrupted", methods)
	}
	if !strings.Contains(bridge.Request("thread/goal/set"), `"status":"paused"`) || !strings.Contains(bridge.Request("turn/interrupt"), `"turnId":"desktop-turn"`) {
		t.Fatalf("goal/set=%s interrupt=%s", bridge.Request("thread/goal/set"), bridge.Request("turn/interrupt"))
	}
	if slices.Contains(methods, "thread/unsubscribe") {
		t.Fatalf("methods=%v, want the app's own view of the thread left subscribed", methods)
	}
}

func TestStopRunPausesARealThreadsGoalSoAClientThatResumesItStartsNoTurn(t *testing.T) {
	realManagedCodexWith(t, &slowModel{})
	ctx := context.Background()
	codex := isolatedManagedRuntime(t)
	owner, err := dialManagedCodex(ctx)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { owner.Close() })
	started, err := owner.Request(ctx, "thread/start", map[string]any{"cwd": t.TempDir()}, codexAppServerWait)
	if err != nil {
		t.Fatal(err)
	}
	threadID := gjson.Get(codexJSON(started), "result.thread.id").String()
	if _, err := owner.Request(ctx, "thread/goal/set", map[string]any{"threadId": threadID, "objective": "keep going", "status": "active"}, codexAppServerWait); err != nil {
		t.Fatal(err)
	}
	turns := func() []gjson.Result {
		read := mustRequest(t, owner, "thread/read", map[string]any{"threadId": threadID, "includeTurns": true})
		return gjson.Get(codexJSON(read), "result.thread.turns").Array()
	}
	testkit.Eventually(t, "the goal to start a turn", 30*time.Second, func() bool {
		list := turns()
		return len(list) > 0 && list[len(list)-1].Get("status").String() == "inProgress"
	})
	if _, err := owner.Request(ctx, "thread/unsubscribe", map[string]any{"threadId": threadID}, codexAppServerWait); err != nil {
		t.Fatal(err)
	}
	session, err := codex.Resolve(ctx, threadID)
	if err != nil {
		t.Fatal(err)
	}

	run, err := codex.StopRun(ctx, session)
	if err != nil || !run.Stopped || !run.GoalPaused {
		t.Fatalf("run=%+v err=%v, want the turn stopped and the goal paused", run, err)
	}
	stoppedAt := len(turns())
	viewer, err := dialManagedCodex(ctx)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { viewer.Close() })
	if _, err := viewer.Request(ctx, "thread/resume", map[string]any{"threadId": threadID, "excludeTurns": true}, codexAppServerWait); err != nil {
		t.Fatal(err)
	}
	time.Sleep(3 * time.Second)
	list := turns()
	if len(list) != stoppedAt || list[len(list)-1].Get("status").String() == "inProgress" {
		t.Fatalf("turns went from %d to %d (last %s) after a client resumed the stopped thread", stoppedAt, len(list), list[len(list)-1].Get("status"))
	}
	goal := gjson.Get(codexJSON(mustRequest(t, owner, "thread/goal/get", map[string]any{"threadId": threadID})), "result.goal.status").String()
	status := gjson.Get(codexJSON(mustRequest(t, owner, "thread/read", map[string]any{"threadId": threadID})), "result.thread.status.type").String()
	if goal != surface.GoalStatusPaused || status != "idle" {
		t.Fatalf("goal=%s status=%s, want a paused goal on an idle thread", goal, status)
	}
}
