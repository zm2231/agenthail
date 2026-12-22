package daemon

import (
	"bufio"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log"
	"net"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"syscall"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/zm2231/agenthail/internal/claudehost"
	"github.com/zm2231/agenthail/internal/claudehost/claudehosttest"
	"github.com/zm2231/agenthail/internal/notify"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/registry/registrytest"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/claudesurface"
	"github.com/zm2231/agenthail/internal/testkit"
)

func hostRegistry(t *testing.T) *registry.Registry {
	t.Helper()
	r, err := registry.Open(registrytest.Path(t))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { r.Close() })
	return r
}

func hostedSession(t *testing.T, claude *claudesurface.Claude, id string) surface.Session {
	t.Helper()
	var found surface.Session
	testkit.Eventually(t, "the host session to be listed", 15*time.Second, func() bool {
		sessions, err := claude.List(context.Background())
		if err != nil {
			t.Fatal(err)
		}
		for _, session := range sessions {
			if session.ID == id && session.RuntimeKind == surface.RuntimeClaudeHost {
				found = session
				return true
			}
		}
		return false
	})
	return found
}

func turnOrigin(t *testing.T, turn claudehosttest.Turn) string {
	t.Helper()
	var origin struct {
		Kind string `json:"kind"`
	}
	if err := json.Unmarshal(turn.Origin, &origin); err != nil {
		t.Fatal(err)
	}
	return origin.Kind
}

func TestAPersonsMessageToAHostSessionIsDeliveredUnderItsIntentUUID(t *testing.T) {
	fixture := claudehosttest.New(t, "")
	client := fixture.Start(t)
	id := uuid.NewString()
	fixture.Open(t, client, id)
	claude := claudesurface.NewClaude(nil, fixture.Home)
	session := hostedSession(t, claude, id)
	r := hostRegistry(t)
	if err := r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	d := newTestDaemon(t, r, []surface.Surface{claude})
	ctx := context.Background()

	receipt, err := d.dispatcher().DeliverWithOptions(ctx, claude, &session, "sent now", "", surface.SendOptions{Author: surface.AuthorPerson})
	if err != nil {
		t.Fatal(err)
	}
	intent, err := r.DeliveryIntent(receipt.DeliveryID)
	if err != nil {
		t.Fatal(err)
	}
	if receipt.Evidence != surface.EvidenceDelivered || receipt.TurnID != intent.UUID {
		t.Fatalf("receipt = %+v, want delivered with turn %s", receipt, intent.UUID)
	}
	testkit.Eventually(t, "the first turn to end", 15*time.Second, func() bool { return hostState(t, client, id) == "idle" })

	queued, err := r.RecordDeliveryIntent(registry.DeliveryIntentInput{SenderSessionID: surface.PersonSessionID, TargetSessionID: id, Message: "sent from the queue", Status: registry.DeliveryIntentSubmitted, Evidence: surface.EvidenceSubmitted})
	if err != nil {
		t.Fatal(err)
	}
	if _, _, err := r.QueueDeliveryUsingIntent(queued.ID, "sent from the queue", "", surface.SendOptions{Author: surface.AuthorPerson}); err != nil {
		t.Fatal(err)
	}
	d.drainMessageQueue(ctx, claude, &session)

	testkit.Eventually(t, "both turns", 15*time.Second, func() bool { return len(fixture.Turns(t, id)) == 2 })
	turns := fixture.Turns(t, id)
	for i, want := range []struct{ uuid, text string }{{intent.UUID, "sent now"}, {queued.UUID, "sent from the queue"}} {
		if turns[i].UUID != want.uuid || turns[i].Text != want.text || turnOrigin(t, turns[i]) != "human" {
			t.Fatalf("turn %d = %+v, want a human turn %q under %s", i, turns[i], want.text, want.uuid)
		}
	}
}

func TestAPersonCompactsAHostSessionFromTheDashboard(t *testing.T) {
	fixture := claudehosttest.New(t, "")
	client := fixture.Start(t)
	id := uuid.NewString()
	fixture.Open(t, client, id)
	claude := claudesurface.NewClaude(nil, fixture.Home)
	session := hostedSession(t, claude, id)
	r := hostRegistry(t)
	if err := r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	d := newTestDaemon(t, r, []surface.Surface{claude})
	ctx := context.Background()
	if _, err := d.dispatcher().DeliverWithOptions(ctx, claude, &session, "hello", "", surface.SendOptions{Author: surface.AuthorPerson}); err != nil {
		t.Fatal(err)
	}
	testkit.Eventually(t, "the turn", 15*time.Second, func() bool { return len(fixture.Turns(t, id)) == 1 })
	// Claude writes the conversation's transcript, which the compact reads,
	// after the turn starts; the host is idle once the turn has ended.
	testkit.Eventually(t, "the turn to end", 15*time.Second, func() bool { return hostState(t, client, id) == "idle" })

	result, err := d.doSessionAction(ctx, principal{Kind: principalPerson}, dashboardActionRequest{SessionID: id, Action: "compact"})
	if err != nil {
		t.Fatalf("compact action: %v", err)
	}
	d.drainMessageQueue(ctx, claude, &session)
	testkit.Eventually(t, fmt.Sprintf("the queued compact of action %+v delivered", result), 15*time.Second, func() bool {
		history, err := r.ListHistory(20, id)
		if err != nil {
			t.Fatal(err)
		}
		return slices.ContainsFunc(history, func(entry registry.HistoryEntry) bool {
			return entry.Kind == "delivered" && entry.Message == "compact" && entry.Evidence == surface.EvidenceDelivered
		})
	})
}

func TestAnIdleHostSessionIsCompactedAndItsNextTurnSaysTheCompactionWasIdle(t *testing.T) {
	fixture := claudehosttest.New(t, "")
	client := fixture.Start(t)
	id := uuid.NewString()
	fixture.Open(t, client, id)
	claude := claudesurface.NewClaude(nil, fixture.Home)
	session := hostedSession(t, claude, id)
	r := hostRegistry(t)
	if err := r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	d := newTestDaemon(t, r, []surface.Surface{claude})
	ctx := context.Background()
	if _, err := d.dispatcher().DeliverWithOptions(ctx, claude, &session, "hello", "", surface.SendOptions{Author: surface.AuthorPerson}); err != nil {
		t.Fatal(err)
	}
	testkit.Eventually(t, "the turn in the transcript", 15*time.Second, func() bool {
		session = hostedSession(t, claude, id)
		data, _ := os.ReadFile(session.Transcript)
		return session.Transcript != "" && strings.Contains(string(data), `"type":"assistant"`)
	})
	now := time.Now()
	large := fmt.Sprintf(`{"type":"assistant","uuid":%q,"timestamp":%q,"sessionId":%q,"message":{"id":"msg-large","model":"claude-fixture","role":"assistant","content":[{"type":"text","text":"done"}],"usage":{"input_tokens":10,"cache_creation_input_tokens":5000,"cache_read_input_tokens":245000,"output_tokens":5,"cache_creation":{"ephemeral_1h_input_tokens":5000,"ephemeral_5m_input_tokens":0}}}}`+"\n", uuid.NewString(), now.Add(-55*time.Minute).UTC().Format(time.RFC3339Nano), id)
	transcript, err := os.OpenFile(session.Transcript, os.O_APPEND|os.O_WRONLY, 0)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := transcript.WriteString(large); err != nil {
		t.Fatal(err)
	}
	transcript.Close()
	session.Status = surface.StatusIdle
	raw, _ := json.Marshal(session)
	if _, _, err := r.RecordCatalogSession(registry.CatalogSessionState{Session: session, Project: json.RawMessage(`null`), Checkout: json.RawMessage(`{}`), ObservedAt: now, ProjectionFingerprint: string(raw)}, registry.CatalogEvent{DedupeKey: id, Type: "session.upserted", EntityID: id, Payload: json.RawMessage(`{}`)}); err != nil {
		t.Fatal(err)
	}

	d.compactIdle(ctx, now, map[string]idleTranscript{})
	d.drainMessageQueue(ctx, claude, &session)
	testkit.Eventually(t, "the idle compact to record its request", 20*time.Second, func() bool {
		requests, err := r.IdleCompactionRequests(id)
		return err == nil && len(requests) == 1
	})
	if _, err := d.dispatcher().DeliverWithOptions(ctx, claude, &session, "after the compaction", "", surface.SendOptions{Author: surface.AuthorPerson}); err != nil {
		t.Fatal(err)
	}
	var triggers []string
	testkit.Eventually(t, "the next turn to report its compactions", 20*time.Second, func() bool {
		page, err := d.readProviderHistoryPage(ctx, &session, claude, 0, 20)
		if err != nil {
			t.Fatal(err)
		}
		triggers = nil
		for _, item := range page.Items {
			if item.Kind == "done" && item.Turn != nil && len(item.Turn.Compactions) > 0 {
				triggers = triggers[:0]
				for _, compaction := range item.Turn.Compactions {
					triggers = append(triggers, compaction.Trigger)
				}
			}
		}
		return len(triggers) > 0
	})
	if !slices.Equal(triggers, []string{surface.CompactionIdle}) {
		t.Fatalf("compactions before the next turn = %v, want the one idle compaction", triggers)
	}
}

func TestAStoppedDaemonLeavesNoClaudeHostSupervisorRunning(t *testing.T) {
	entered := make(chan struct{})
	release := make(chan struct{})
	var returned atomic.Bool
	manager := &claudehost.Manager{Home: t.TempDir(), Launch: func() (claudehost.Launch, error) {
		close(entered)
		<-release
		returned.Store(true)
		return claudehost.Launch{}, errors.New("no Claude host in this test")
	}}
	d := newTestDaemon(t, hostRegistry(t), nil)
	d.SetClaudeHost(manager)
	ctx, cancel := context.WithCancel(context.Background())
	done := make(chan struct{})
	go func() {
		defer close(done)
		_ = d.Run(ctx)
	}()
	<-entered
	cancel()
	select {
	case <-done:
		close(release)
		t.Fatal("Run returned while its Claude host supervisor was still running")
	case <-time.After(200 * time.Millisecond):
	}
	close(release)
	<-done
	if !returned.Load() {
		t.Fatal("Run returned before its Claude host supervisor finished")
	}
}

func TestARestartedDaemonAttachesToTheRunningHostAndKeepsItsSessions(t *testing.T) {
	fixture := claudehosttest.New(t, "")
	r := hostRegistry(t)
	run := func(manager *claudehost.Manager) (stop func()) {
		d := newTestDaemon(t, r, nil)
		d.SetClaudeHost(manager)
		ctx, cancel := context.WithCancel(context.Background())
		done := make(chan struct{})
		go func() {
			defer close(done)
			_ = d.Run(ctx)
		}()
		return func() {
			cancel()
			<-done
		}
	}
	client := claudehost.NewClient(fixture.Home)
	hello := func(expected int) claudehost.Hello {
		t.Helper()
		var lastErr error
		for deadline := time.Now().Add(15 * time.Second); time.Now().Before(deadline); time.Sleep(25 * time.Millisecond) {
			ctx, cancel := context.WithTimeout(context.Background(), time.Second)
			got, err := client.Hello(ctx)
			cancel()
			if err == nil {
				return got
			}
			lastErr = err
		}
		t.Fatalf("timed out waiting for the host\n%s", fixture.Diagnose(expected, lastErr))
		return claudehost.Hello{}
	}

	stop := run(fixture.Manager(t, "1.0.0"))
	first := hello(0)
	failf := func(format string, args ...any) {
		t.Helper()
		t.Fatalf(format+"\n%s", append(args, fixture.Diagnose(first.PID, nil))...)
	}
	id := uuid.NewString()
	opened := fixture.Open(t, client, id)
	stop()

	if !claudehosttest.Alive(first.PID) || !claudehosttest.Alive(opened.PID) {
		failf("the host and its session outlive the daemon")
	}
	if alone := hello(first.PID); alone.PID != first.PID {
		failf("with no daemon running, host %d answered, want %d", alone.PID, first.PID)
	}
	stop = run(fixture.Manager(t, "1.0.0"))
	defer stop()
	time.Sleep(300 * time.Millisecond)
	if again := hello(first.PID); again.PID != first.PID {
		failf("restarted daemon reached host %d, want the running host %d", again.PID, first.PID)
	}
	lock, err := os.Open(filepath.Join(fixture.Home, ".agenthail", "claude-host", "lock"))
	if err != nil {
		t.Fatal(err)
	}
	defer lock.Close()
	if err := syscall.Flock(int(lock.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); err != syscall.EWOULDBLOCK {
		failf("host lock = %v, want held by the one running host", err)
	}
	listing, err := client.List(context.Background())
	if err != nil {
		failf("list: %v", err)
	}
	if len(listing.Sessions) != 1 || listing.Sessions[0].SessionID != id || listing.Sessions[0].PID != opened.PID {
		failf("sessions = %+v, want %s still on pid %d", listing.Sessions, id, opened.PID)
	}
	log, err := os.ReadFile(filepath.Join(fixture.Home, ".agenthail", "claude-host", "host.log"))
	if err != nil {
		t.Fatal(err)
	}
	if starts := strings.Count(string(log), "listening"); starts != 1 {
		failf("host started %d times", starts)
	}
}

func TestAHostThatExitsWhileRunningIsLoggedWithItsLogPath(t *testing.T) {
	fixture := claudehosttest.New(t, "")
	d := newTestDaemon(t, hostRegistry(t), nil)
	manager := fixture.Manager(t, "test")
	d.SetClaudeHost(manager)
	var logged strings.Builder
	d.log = log.New(&logged, "", 0)
	ctx := context.Background()

	first := d.checkClaudeHost(ctx, claudeHostCheck{})
	if again := d.checkClaudeHost(ctx, first); again != first {
		t.Fatalf("second check = %+v, want the same host %+v", again, first)
	}
	if logged.String() != "Claude host: running\n" {
		t.Fatalf("log while the host runs:\n%s", logged.String())
	}

	fixture.KillHost(t)
	replaced := d.checkClaudeHost(ctx, first)
	if replaced.status != "running" || replaced.pid == first.pid {
		t.Fatalf("check after the host exited = %+v, want a new running host", replaced)
	}
	want := fmt.Sprintf("Claude host: pid %d is gone and pid %d now runs; see %s\n", first.pid, replaced.pid, manager.LogPath())
	if !strings.HasSuffix(logged.String(), want) {
		t.Fatalf("log after the host exited:\n%s\nwant it to end with:\n%s", logged.String(), want)
	}
}

// A copy of an update that stranded a session: a protocol 1 host ran it, its
// Claude asked a person for approval on a turn it started itself, and the old
// daemon's drain closed its input. Claude refused the prompt and kept
// running, and the host kept listing the prompt. Installing this build stops
// that host; the dead prompt stops showing, an answer to it clears it, and
// once the stranded Claude exits the next message resumes the conversation in
// the new host and is answered.
func TestAnUpdateFromAProtocol1HostClearsItsDeadRequestAndResumesTheSession(t *testing.T) {
	for _, test := range []struct{ name, prompt string }{{"approval", "TOOL"}, {"question", "QUESTION"}} {
		t.Run(test.name, func(t *testing.T) { updateFromAProtocol1Host(t, test.prompt) })
	}
}

func updateFromAProtocol1Host(t *testing.T, prompt string) {
	fixture := claudehosttest.New(t, "")
	ctx := context.Background()
	// Reaching a conversation reads Claude's background jobs; there are none.
	agents := filepath.Join(fixture.Home, "claude-agents")
	if err := os.WriteFile(agents, []byte("#!/bin/sh\necho '[]'\n"), 0700); err != nil {
		t.Fatal(err)
	}
	t.Setenv("AGENTHAIL_CLAUDE_BIN", agents)
	fixture.StartProtocol1Host(t, "0.2.44")
	client := claudehost.NewClient(fixture.Home)
	id := uuid.NewString()
	opened := fixture.Open(t, client, id)
	claude := claudesurface.NewClaude(nil, fixture.Home)
	session := hostedSession(t, claude, id)
	r := hostRegistry(t)
	if err := r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	d := newTestDaemon(t, r, []surface.Surface{claude})
	d.log = log.New(io.Discard, "", 0)

	fixture.Peer(t, opened.PID, prompt)
	var request string
	testkit.Eventually(t, "the session to wait on the request", 15*time.Second, func() bool {
		observation, err := d.observeTurn(ctx, claude, &session)
		if err != nil || observation.WaitingOn == nil {
			return false
		}
		request = askRef(r, observation.WaitingOn.ID)
		return true
	})
	if err := client.Drain(ctx); err != nil {
		t.Fatal(err)
	}
	testkit.Eventually(t, "Claude to refuse the prompt", 15*time.Second, func() bool {
		turns := fixture.Turns(t, id)
		return len(turns) == 1 && strings.Contains(turns[0].Reply, ":error:")
	})
	if listing, err := client.List(ctx); err != nil || len(listing.Sessions) != 1 || len(listing.Sessions[0].Requests) != 1 {
		t.Fatalf("protocol 1 listing after the drain = %+v, %v; want the dead prompt still listed", listing, err)
	}

	d.SetClaudeHost(fixture.Manager(t, "0.2.48"))
	if check := d.checkClaudeHost(ctx, claudeHostCheck{}); check.status != "running" {
		t.Fatalf("host after the install = %+v", check)
	}
	if !claudehosttest.Alive(opened.PID) {
		t.Fatal("the stranded Claude was stopped by the install")
	}
	answer := httptest.NewRecorder()
	decision := surface.Response{Choices: []string{"allow"}}
	if prompt == "QUESTION" {
		decision = surface.Response{Answers: map[string]string{"Which color?": "Blue"}}
	}
	result, err := answerRequest(ctx, d, claude, &session, request, decision)
	writeActionResult(answer, result, err)
	if answer.Code != http.StatusConflict {
		t.Fatalf("answer to the dead prompt = %d %s, want 409", answer.Code, answer.Body)
	}
	if waiting, _, err := recordedWait(r, id); err != nil || waiting != nil {
		t.Fatalf("waiting after the stale answer = %+v, %v; want none", waiting, err)
	}
	state, err := claude.Requests(ctx, &session)
	if err != nil || len(state.Requests) != 0 {
		t.Fatalf("requests after the install = %+v, %v; want none", state, err)
	}

	queued, err := d.dispatcher().DeliverWithOptions(ctx, claude, &session, "while it runs", "", surface.SendOptions{Author: surface.AuthorPerson})
	if err != nil || queued.Evidence != surface.EvidenceQueued {
		t.Fatalf("a message while the stranded Claude runs = %+v, %v; want queued", queued, err)
	}
	time.Sleep(300 * time.Millisecond)
	if turns := fixture.Turns(t, id); len(turns) != 1 {
		t.Fatalf("turns while the stranded Claude runs = %+v, want none new", turns)
	}
	_ = syscall.Kill(opened.PID, syscall.SIGTERM)
	testkit.Eventually(t, "the stranded Claude to exit", 15*time.Second, func() bool { return !claudehosttest.Alive(opened.PID) })
	receipt, err := d.dispatcher().DeliverWithOptions(ctx, claude, &session, "after it exited", "", surface.SendOptions{Author: surface.AuthorPerson})
	if err != nil || receipt.Evidence != surface.EvidenceDelivered {
		t.Fatalf("the next message after the stranded Claude exited = %+v, %v; want delivered", receipt, err)
	}
	testkit.Eventually(t, "the answer from the new host", 15*time.Second, func() bool {
		turns := fixture.Turns(t, id)
		return len(turns) == 2 && turns[1].Reply == "echo:after it exited" && turns[1].PID != opened.PID
	})
}

// After an update the daemon's request watcher follows the new host, while
// the retiring one still runs a session waiting on a person: a request the
// new host opens asks for a catalog pass at once.
func TestTheRequestWatcherFollowsTheNewHostWhileTheOldOneRetires(t *testing.T) {
	fixture := claudehosttest.New(t, "")
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	client, err := fixture.Manager(t, "1.0.0").Ensure(ctx)
	if err != nil {
		t.Fatal(err)
	}
	old, _ := client.Hello(ctx)
	waiting := uuid.NewString()
	opened := fixture.Open(t, client, waiting)
	fixture.Peer(t, opened.PID, "TOOL")
	d := newTestDaemon(t, hostRegistry(t), nil)
	d.log = log.New(io.Discard, "", 0)
	d.SetClaudeHost(fixture.Manager(t, "1.0.0"))
	watched := make(chan struct{})
	go func() {
		defer close(watched)
		d.watchClaudeHostRequests(ctx)
	}()
	defer func() {
		cancel()
		<-watched
	}()
	select {
	case <-d.catalogNudge:
	case <-time.After(10 * time.Second):
		t.Fatal("the watcher did not report the old host's request")
	}

	if client, err = fixture.Manager(t, "1.1.0").Ensure(ctx); err != nil {
		t.Fatal(err)
	}
	fresh := uuid.NewString()
	if _, err := client.Open(ctx, claudehost.OpenRequest{SessionID: fresh, Cwd: fixture.Cwd}); err != nil {
		t.Fatal(err)
	}
	time.Sleep(claudeHostWatchRetryWait + 500*time.Millisecond)
	for quiet := false; !quiet; {
		select {
		case <-d.catalogNudge:
		case <-time.After(300 * time.Millisecond):
			quiet = true
		}
	}
	if _, err := client.Send(ctx, claudehost.SendRequest{SessionID: fresh, UUID: uuid.NewString(), Text: "TOOL"}); err != nil {
		t.Fatal(err)
	}
	select {
	case <-d.catalogNudge:
	case <-time.After(5 * time.Second):
		t.Fatal("a request on the new host asked for no catalog pass")
	}
	if !claudehosttest.Alive(old.PID) {
		t.Fatal("the old host left while its session waited on a person")
	}
}

// A protocol 2 host retiring under this build's daemon keeps the prompt its
// session waits on answerable: the daemon lists it, the person's answer
// reaches Claude through the old host, and the session's next message after
// the old host leaves with it resumes the conversation on this build's host.
func TestAnUpdateFromAProtocol2HostAnswersItsPromptThroughTheNewDaemon(t *testing.T) {
	for _, test := range []struct {
		name, prompt, reply string
		decision            surface.Response
	}{
		{name: "approval", prompt: "TOOL", decision: surface.Response{Choices: []string{"allow"}}, reply: "tool:allow:"},
		{name: "question", prompt: "QUESTION", decision: surface.Response{Answers: map[string]string{"Which color?": "Blue"}}, reply: `question:allow:{"Which color?":"Blue"}`},
	} {
		t.Run(test.name, func(t *testing.T) {
			fixture := claudehosttest.New(t, "")
			ctx := context.Background()
			agents := filepath.Join(fixture.Home, "claude-agents")
			if err := os.WriteFile(agents, []byte("#!/bin/sh\necho '[]'\n"), 0700); err != nil {
				t.Fatal(err)
			}
			t.Setenv("AGENTHAIL_CLAUDE_BIN", agents)
			old := fixture.StartProtocol2Host(t, "0.2.50")
			client := claudehost.NewClient(fixture.Home)
			id := uuid.NewString()
			opened := fixture.Open(t, client, id)
			claude := claudesurface.NewClaude(nil, fixture.Home)
			session := hostedSession(t, claude, id)
			r := hostRegistry(t)
			if err := r.RecordObservedSession(session); err != nil {
				t.Fatal(err)
			}
			d := newTestDaemon(t, r, []surface.Surface{claude})
			d.log = log.New(io.Discard, "", 0)
			fixture.Peer(t, opened.PID, test.prompt)
			testkit.Eventually(t, "the session to wait on the request", 15*time.Second, func() bool {
				observation, err := d.observeTurn(ctx, claude, &session)
				return err == nil && observation.WaitingOn != nil
			})

			d.SetClaudeHost(fixture.Manager(t, "0.2.51"))
			if check := d.checkClaudeHost(ctx, claudeHostCheck{}); check.status != "running" || check.pid == old.PID {
				t.Fatalf("host after the install = %+v", check)
			}
			if hello, err := client.Hello(ctx); err != nil || hello.Protocol != claudehost.Protocol {
				t.Fatalf("hello after the install = %+v, %v", hello, err)
			}
			state, err := claude.Requests(ctx, &session)
			if err != nil || len(state.Requests) != 1 {
				t.Fatalf("requests through the retiring protocol 2 host = %+v, %v", state, err)
			}
			answer := httptest.NewRecorder()
			result, err := answerRequest(ctx, d, claude, &session, state.Requests[0].ID, test.decision)
			writeActionResult(answer, result, err)
			if answer.Code != http.StatusOK {
				t.Fatalf("answer through the retiring protocol 2 host = %d %s", answer.Code, answer.Body)
			}
			testkit.Eventually(t, "the answer to reach Claude and the old host to leave with its session", 15*time.Second, func() bool {
				turns := fixture.Turns(t, id)
				return len(turns) == 1 && turns[0].Reply == test.reply && !claudehosttest.Alive(old.PID) && !claudehosttest.Alive(opened.PID)
			})
			if waiting, _, err := recordedWait(r, id); err != nil || waiting != nil {
				t.Fatalf("waiting after the answer = %+v, %v; want none", waiting, err)
			}

			receipt, err := d.dispatcher().DeliverWithOptions(ctx, claude, &session, "after the update", "", surface.SendOptions{Author: surface.AuthorPerson})
			if err != nil || receipt.Evidence != surface.EvidenceDelivered {
				t.Fatalf("the next message = %+v, %v; want delivered", receipt, err)
			}
			testkit.Eventually(t, "the answer from this build's host", 15*time.Second, func() bool {
				turns := fixture.Turns(t, id)
				return len(turns) == 2 && turns[1].Reply == "echo:after the update" && turns[1].PID != opened.PID
			})
		})
	}
}

func TestAMessageFromAPromptingSessionReachesABypassHostSessionAsALabelledTurnClaudeNeverHolds(t *testing.T) {
	fixture := claudehosttest.New(t, "")
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	client := fixture.Start(t)
	sender, target := uuid.NewString(), uuid.NewString()
	fixture.Open(t, client, sender)
	fixture.OpenInMode(t, client, target, "bypassPermissions")
	claude := claudesurface.NewClaude(nil, fixture.Home)
	senderSession, targetSession := hostedSession(t, claude, sender), hostedSession(t, claude, target)
	r := hostRegistry(t)
	for _, session := range []surface.Session{senderSession, targetSession} {
		if err := r.RecordObservedSession(session); err != nil {
			t.Fatal(err)
		}
	}
	if err := r.SetAlias("worker", sender); err != nil {
		t.Fatal(err)
	}
	d := newTestDaemon(t, r, []surface.Surface{claude})
	d.log = log.New(io.Discard, "", 0)
	d.SetClaudeHost(fixture.Manager(t, "test"))
	watched := make(chan struct{})
	go func() {
		defer close(watched)
		d.watchClaudeHostRequests(ctx)
	}()
	defer func() {
		cancel()
		<-watched
	}()

	receipt, err := d.dispatcher().DeliverWithOptions(ctx, claude, &targetSession, "from a prompting session", "", surface.SendOptions{SourceSessionID: sender})
	if err != nil {
		t.Fatal(err)
	}
	testkit.Eventually(t, "the message to reach the session", 15*time.Second, func() bool { return len(fixture.Turns(t, target)) == 1 })
	if turn := fixture.Turns(t, target)[0]; turn.Text != "[from @worker] from a prompting session" || len(turn.Origin) != 0 && string(turn.Origin) != "null" {
		t.Fatalf("turn = %+v, want the worker's words in the host's input under its label", turn)
	}
	if _, found, err := r.DeliveryAskOf(receipt.DeliveryID); err != nil || found {
		t.Fatalf("delivery ask found=%v err=%v, want no problem with a message that arrived", found, err)
	}
}

func TestASessionStreamOpenedOnANewHostSessionDeliversItsFirstReply(t *testing.T) {
	fixture := claudehosttest.New(t, "")
	client := fixture.Start(t)
	id := uuid.NewString()
	fixture.Open(t, client, id)
	claude := claudesurface.NewClaude(nil, fixture.Home)
	session := hostedSession(t, claude, id)
	r := hostRegistry(t)
	if err := r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	d := newTestDaemon(t, r, []surface.Surface{claude})
	t.Cleanup(d.sources.shutdown)
	server := httptest.NewServer(dashboardRouter(d))
	defer server.Close()
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer cancel()
	request, err := http.NewRequestWithContext(ctx, http.MethodGet, server.URL+"/api/v1/session-stream?id="+id+"&after=0", nil)
	if err != nil {
		t.Fatal(err)
	}
	request.Header.Set("Authorization", "Bearer secret")
	response, err := http.DefaultClient.Do(request)
	if err != nil {
		t.Fatal(err)
	}
	defer response.Body.Close()
	if response.StatusCode != http.StatusOK {
		body, _ := io.ReadAll(response.Body)
		t.Fatalf("a session stream opened before the first turn is refused: status %d %s", response.StatusCode, body)
	}
	path := filepath.Join(fixture.Home, ".claude", "projects", "a-folder-claude-named", id+".jsonl")
	if err := os.MkdirAll(filepath.Dir(path), 0700); err != nil {
		t.Fatal(err)
	}
	transcript := `{"type":"user","uuid":"u1","message":{"content":"say hello"}}` + "\n" +
		`{"type":"assistant","uuid":"a1","message":{"id":"m1","stop_reason":"end_turn","content":[{"type":"text","text":"the first reply"}]}}` + "\n"
	if err := os.WriteFile(path, []byte(transcript), 0600); err != nil {
		t.Fatal(err)
	}
	reader := bufio.NewReader(response.Body)
	for {
		line, err := reader.ReadString('\n')
		if err != nil {
			t.Fatalf("the first reply never reached the open stream: %v", err)
		}
		if strings.HasPrefix(line, "data: ") && strings.Contains(line, "the first reply") {
			return
		}
	}
}

func newHostedSourceFixture(t *testing.T) (*claudesurface.Claude, surface.Session, *registry.Registry, string) {
	t.Helper()
	fixture := claudehosttest.New(t, "")
	client := fixture.Start(t)
	id := uuid.NewString()
	fixture.Open(t, client, id)
	claude := claudesurface.NewClaude(nil, fixture.Home)
	session := hostedSession(t, claude, id)
	r := hostRegistry(t)
	if err := r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	return claude, session, r, filepath.Join(fixture.Home, ".claude", "projects", "a-folder-claude-named", id+".jsonl")
}

func writeFirstTurn(t *testing.T, path string) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(path), 0700); err != nil {
		t.Fatal(err)
	}
	transcript := `{"type":"user","uuid":"u1","message":{"content":"say hello"}}` + "\n" +
		`{"type":"assistant","uuid":"a1","message":{"id":"m1","stop_reason":"end_turn","content":[{"type":"text","text":"the first reply"}]}}` + "\n"
	if err := os.WriteFile(path, []byte(transcript), 0600); err != nil {
		t.Fatal(err)
	}
}

func detachedSource(manager *sessionSourceManager, session surface.Session, adapter surface.Surface) *sessionSource {
	return &sessionSource{manager: manager, session: session, adapter: adapter, epoch: "seed", ctx: context.Background(), followers: map[uint64]chan struct{}{}}
}

func TestAViewerThatReconnectsBeforeTheFirstTurnStillGetsTheFirstReply(t *testing.T) {
	claude, session, r, path := newHostedSourceFixture(t)
	manager := newTestSourceManager(t, r)
	if err := detachedSource(manager, session, claude).loadSeed(); err != nil {
		t.Fatal(err)
	}
	again := detachedSource(manager, session, claude)
	if err := again.loadSeed(); err != nil || !again.session.TranscriptFromStart {
		t.Fatalf("a source started again before the first turn: err=%v fromStart=%v", err, again.session.TranscriptFromStart)
	}
	writeFirstTurn(t, path)
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	replied := make(chan struct{}, 1)
	streamed := again.session
	go claude.Stream(ctx, &streamed, "", func(event surface.StreamEvent) {
		if event.Text == "the first reply" {
			select {
			case replied <- struct{}{}:
			default:
			}
		}
	}, 8*time.Second)
	select {
	case <-replied:
	case <-ctx.Done():
		t.Fatal("the first reply never reached the source started again")
	}
}

func TestAHostedTranscriptThatGoesMissingIsNotReadAsNewByTheNextSource(t *testing.T) {
	claude, session, r, path := newHostedSourceFixture(t)
	manager := newTestSourceManager(t, r)
	t.Cleanup(manager.shutdown)
	subscription, err := manager.subscribe(&session, claude)
	if err != nil {
		t.Fatal(err)
	}
	entries := followJournal(t, manager, session.ID, subscription)
	writeFirstTurn(t, path)
	deadline := time.After(10 * time.Second)
	for streamed := false; !streamed; {
		select {
		case entry := <-entries:
			streamed = strings.Contains(string(entry.Payload), "the first reply")
		case <-deadline:
			t.Fatal("the source never streamed the new transcript")
		}
	}
	subscription.Cancel()
	if err := os.Remove(path); err != nil {
		t.Fatal(err)
	}
	next := detachedSource(manager, session, claude)
	if err := next.loadSeed(); err == nil || !strings.Contains(err.Error(), "transcript is unavailable") || next.session.TranscriptFromStart {
		t.Fatalf("a transcript that went missing is reported, not read as new: err=%v fromStart=%v", err, next.session.TranscriptFromStart)
	}
}

// A request open on a session survives host updates: through one update, and
// through a second one with a restarted daemon while the first retiring host
// still holds it, the session waits on that request, the daemon lists it,
// and the person's answer reaches Claude.
func TestAnOpenRequestStaysAnswerableThroughHostUpdates(t *testing.T) {
	for _, test := range []struct {
		name    string
		updates []string
	}{
		{name: "one update", updates: []string{"1.1.0"}},
		{name: "two updates and a daemon restart", updates: []string{"1.1.0", "1.2.0"}},
	} {
		t.Run(test.name, func(t *testing.T) {
			fixture := claudehosttest.New(t, "")
			ctx := context.Background()
			agents := filepath.Join(fixture.Home, "claude-agents")
			if err := os.WriteFile(agents, []byte("#!/bin/sh\necho '[]'\n"), 0700); err != nil {
				t.Fatal(err)
			}
			t.Setenv("AGENTHAIL_CLAUDE_BIN", agents)
			client, err := fixture.Manager(t, "1.0.0").Ensure(ctx)
			if err != nil {
				t.Fatal(err)
			}
			id := uuid.NewString()
			opened := fixture.Open(t, client, id)
			claude := claudesurface.NewClaude(nil, fixture.Home)
			session := hostedSession(t, claude, id)
			r := hostRegistry(t)
			if err := r.RecordObservedSession(session); err != nil {
				t.Fatal(err)
			}
			fixture.Peer(t, opened.PID, "TOOL")
			var request surface.Request
			testkit.Eventually(t, "the request to be listed", 15*time.Second, func() bool {
				state, err := claude.Requests(ctx, &session)
				if err != nil || len(state.Requests) != 1 {
					return false
				}
				request = state.Requests[0]
				return true
			})

			var d *Daemon
			for _, version := range test.updates {
				claude = claudesurface.NewClaude(nil, fixture.Home)
				d = newTestDaemon(t, r, []surface.Surface{claude})
				d.log = log.New(io.Discard, "", 0)
				d.SetClaudeHost(fixture.Manager(t, version))
				if check := d.checkClaudeHost(ctx, claudeHostCheck{}); check.status != "running" {
					t.Fatalf("host after the update to %s = %+v", version, check)
				}
			}

			observation, err := d.observeTurn(ctx, claude, &session)
			if err != nil || observation.WaitingOn == nil || askRef(r, observation.WaitingOn.ID) != request.ID || observation.WaitingOn.Kind != surface.WaitingApproval {
				t.Fatalf("waiting after the updates = %+v, %v; want the open request %s", observation, err, request.ID)
			}
			state, err := claude.Requests(ctx, &session)
			if err != nil || len(state.Requests) != 1 || state.Requests[0].ID != request.ID {
				t.Fatalf("requests after the updates = %+v, %v; want %s", state, err, request.ID)
			}
			answer := httptest.NewRecorder()
			result, err := answerRequest(ctx, d, claude, &session, request.ID, surface.Response{Choices: []string{"allow"}})
			writeActionResult(answer, result, err)
			if answer.Code != http.StatusOK {
				t.Fatalf("answer after the updates = %d %s", answer.Code, answer.Body)
			}
			testkit.Eventually(t, "the answer to reach Claude", 15*time.Second, func() bool {
				turns := fixture.Turns(t, id)
				return len(turns) == 1 && turns[0].Reply == "tool:allow:"
			})
		})
	}
}

// A retiring host that has dropped its oldest events is still followed: the
// daemon picks up from the host's current event, keeps following it while it
// serves a session, and asks for a catalog pass when its request is answered.
func TestTheDaemonFollowsARetiringHostWhoseOldestEventsAreGone(t *testing.T) {
	t.Setenv("AGENTHAIL_CLAUDE_HOST_MAX_EVENTS", "4")
	fixture := claudehosttest.New(t, "")
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	client, err := fixture.Manager(t, "1.0.0").Ensure(ctx)
	if err != nil {
		t.Fatal(err)
	}
	id := uuid.NewString()
	opened := fixture.Open(t, client, id)
	for i := range 3 {
		if _, err := client.Send(ctx, claudehost.SendRequest{SessionID: id, UUID: uuid.NewString(), Text: fmt.Sprintf("turn %d", i)}); err != nil {
			t.Fatal(err)
		}
	}
	testkit.Eventually(t, "the turns", 15*time.Second, func() bool { return len(fixture.Turns(t, id)) == 3 })
	fixture.Peer(t, opened.PID, "TOOL")
	var request claudehost.Request
	testkit.Eventually(t, "the request", 15*time.Second, func() bool {
		listing, err := client.List(ctx)
		if err != nil {
			return false
		}
		for _, session := range listing.Sessions {
			if session.SessionID == id && len(session.Requests) == 1 {
				request = session.Requests[0]
				return true
			}
		}
		return false
	})
	if client, err = fixture.Manager(t, "1.1.0").Ensure(ctx); err != nil {
		t.Fatal(err)
	}
	retiring := client.Retiring()
	if len(retiring) != 1 {
		t.Fatalf("retiring hosts = %v, want the old one", retiring)
	}

	d := newTestDaemon(t, hostRegistry(t), nil)
	var logged strings.Builder
	d.log = log.New(&logged, "", 0)
	followed := make(chan struct{})
	go func() {
		defer close(followed)
		d.watchRetiringClaudeHost(ctx, retiring[0])
	}()
	select {
	case <-followed:
		t.Fatal("the daemon stopped following the retiring host while it still serves a session")
	case <-time.After(time.Second):
	}
	for drained := false; !drained; {
		select {
		case <-d.catalogNudge:
		default:
			drained = true
		}
	}
	if _, err := client.Respond(ctx, id, request.RequestID, claudehost.Decision{Behavior: "allow"}); err != nil {
		t.Fatal(err)
	}
	select {
	case <-d.catalogNudge:
	case <-time.After(5 * time.Second):
		t.Fatal("the answered request on the retiring host asked for no catalog pass")
	}

	if err := retiring[0].Release(ctx, id, claudehosttest.Leaving(t, retiring[0], id)); err != nil {
		t.Fatalf("release the session from the retiring host = %v", err)
	}
	cancelled, stop := context.WithCancel(ctx)
	stopped := make(chan struct{})
	go func() {
		defer close(stopped)
		d.watchRetiringClaudeHost(cancelled, retiring[0])
	}()
	stop()
	select {
	case <-stopped:
	case <-time.After(3 * time.Second):
		t.Fatal("a cancelled daemon kept following the retiring host")
	}

	select {
	case <-followed:
	case <-time.After(15 * time.Second):
		t.Fatal("the daemon kept following the retiring host after its last session went idle and it exited")
	}
	if !strings.Contains(logged.String(), "has exited") {
		t.Fatalf("log = %q, want the retiring host's exit", logged.String())
	}
}

// retiringRequest opens a hosted session, has its Claude ask for a tool, and
// updates the host, so the request is held by a retiring host.
func retiringRequest(t *testing.T) (*claudehosttest.Fixture, surface.Session, surface.Request) {
	t.Helper()
	fixture := claudehosttest.New(t, "")
	ctx := context.Background()
	agents := filepath.Join(fixture.Home, "claude-agents")
	if err := os.WriteFile(agents, []byte("#!/bin/sh\necho '[]'\n"), 0700); err != nil {
		t.Fatal(err)
	}
	t.Setenv("AGENTHAIL_CLAUDE_BIN", agents)
	client, err := fixture.Manager(t, "1.0.0").Ensure(ctx)
	if err != nil {
		t.Fatal(err)
	}
	id := uuid.NewString()
	opened := fixture.Open(t, client, id)
	claude := claudesurface.NewClaude(nil, fixture.Home)
	session := hostedSession(t, claude, id)
	fixture.Peer(t, opened.PID, "TOOL")
	var request surface.Request
	testkit.Eventually(t, "the request to be listed", 15*time.Second, func() bool {
		state, err := claude.Requests(ctx, &session)
		if err != nil || len(state.Requests) != 1 {
			return false
		}
		request = state.Requests[0]
		return true
	})
	if _, err := fixture.Manager(t, "1.1.0").Ensure(ctx); err != nil {
		t.Fatal(err)
	}
	return fixture, session, request
}

// A host that accepts connections and never answers costs the other hosts
// nothing: the session a retiring host runs is still listed with its open
// request, and the request is answered there.
func TestARetiringHostThatDoesNotAnswerHidesNoOtherHostsRequest(t *testing.T) {
	fixture, session, request := retiringRequest(t)
	ctx := context.Background()
	silentHost(t, fixture)

	claude := claudesurface.NewClaude(nil, fixture.Home)
	if listed := hostedSession(t, claude, session.ID); listed.PID != session.PID {
		t.Fatalf("listed pid = %d, want %d", listed.PID, session.PID)
	}
	state, err := claude.Requests(ctx, &session)
	if err != nil || len(state.Requests) != 1 || state.Requests[0].ID != request.ID {
		t.Fatalf("requests beside a silent host = %+v, %v; want %s", state, err, request.ID)
	}
	r := hostRegistry(t)
	if err := r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	d := newTestDaemon(t, r, []surface.Surface{claude})
	d.log = log.New(io.Discard, "", 0)
	answerCtx, cancel := context.WithTimeout(ctx, 5*time.Second)
	defer cancel()
	answer := httptest.NewRecorder()
	result, err := answerRequest(answerCtx, d, claude, &session, request.ID, surface.Response{Choices: []string{"allow"}})
	writeActionResult(answer, result, err)
	if answer.Code != http.StatusOK {
		t.Fatalf("answer beside a silent host = %d %s", answer.Code, answer.Body)
	}
	testkit.Eventually(t, "the answer to reach Claude", 15*time.Second, func() bool {
		turns := fixture.Turns(t, session.ID)
		return len(turns) == 1 && turns[0].Reply == "tool:allow:"
	})
}

// While the retiring host that runs a session does not answer, the session
// stays the host's and its requests are unknown rather than none; once the
// host answers again, its request is listed and answerable.
func TestASessionWhoseRetiringHostDoesNotAnswerKeepsItsRequest(t *testing.T) {
	fixture, session, request := retiringRequest(t)
	ctx := context.Background()
	retiring := claudehost.NewClient(fixture.Home).Retiring()
	if len(retiring) != 1 {
		t.Fatalf("retiring hosts = %d, want 1", len(retiring))
	}
	hello, err := retiring[0].Hello(ctx)
	if err != nil {
		t.Fatal(err)
	}
	claude := claudesurface.NewClaude(nil, fixture.Home)
	hostedSession(t, claude, session.ID)
	if err := syscall.Kill(hello.PID, syscall.SIGSTOP); err != nil {
		t.Fatal(err)
	}
	stopped := true
	defer func() {
		if stopped {
			_ = syscall.Kill(hello.PID, syscall.SIGCONT)
		}
	}()
	time.Sleep(1100 * time.Millisecond)

	sessions, err := claude.List(ctx)
	if err != nil {
		t.Fatal(err)
	}
	var listed *surface.Session
	for i := range sessions {
		if sessions[i].ID == session.ID {
			listed = &sessions[i]
		}
	}
	if listed == nil || listed.RuntimeKind != surface.RuntimeClaudeHost {
		t.Fatalf("session while its host is silent = %+v, want the host's", listed)
	}
	if state, err := claude.Requests(ctx, &session); err == nil {
		t.Fatalf("requests while the host is silent = %+v, want an error", state)
	}

	if err := syscall.Kill(hello.PID, syscall.SIGCONT); err != nil {
		t.Fatal(err)
	}
	stopped = false
	var state surface.RequestState
	testkit.Eventually(t, "the request once the host answers", 15*time.Second, func() bool {
		state, err = claude.Requests(ctx, &session)
		return err == nil && len(state.Requests) == 1 && state.Requests[0].ID == request.ID
	})
}

// A host that stops answering leaves what a session waits on unknown, not
// settled: the request already announced stays announced, so the person's
// notification is not withdrawn while the prompt may still be open.
func TestAnAnnouncedRequestStaysAnnouncedWhileItsHostDoesNotAnswer(t *testing.T) {
	fixture := claudehosttest.New(t, "")
	client := fixture.Start(t)
	id := uuid.NewString()
	opened := fixture.Open(t, client, id)
	claude := claudesurface.NewClaude(nil, fixture.Home)
	session := hostedSession(t, claude, id)
	r := hostRegistry(t)
	if err := r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	d := newTestDaemon(t, r, []surface.Surface{claude})
	d.log = log.New(io.Discard, "", 0)
	d.notifyDesktop = func(string, string, string, string, string, notify.Buttons) error { return nil }
	ctx := context.Background()
	fixture.Peer(t, opened.PID, "TOOL")
	var asked *surface.Waiting
	testkit.Eventually(t, "the request to be announced", 15*time.Second, func() bool {
		if _, err := d.observeTurn(ctx, claude, &session); err != nil {
			t.Fatal(err)
		}
		recorded, announced, err := recordedWait(r, id)
		if err != nil {
			t.Fatal(err)
		}
		asked = recorded
		return recorded != nil && announced
	})

	pids := fixture.HostPIDs(t)
	for _, pid := range pids {
		if err := syscall.Kill(pid, syscall.SIGSTOP); err != nil {
			t.Fatal(err)
		}
	}
	defer func() {
		for _, pid := range pids {
			_ = syscall.Kill(pid, syscall.SIGCONT)
		}
	}()
	for deadline := time.Now().Add(7 * time.Second); time.Now().Before(deadline); time.Sleep(500 * time.Millisecond) {
		observation, err := d.observeTurn(ctx, claude, &session)
		if err != nil {
			t.Fatal(err)
		}
		if observation.WaitingOn == nil || observation.WaitingOn.ID != asked.ID {
			t.Fatalf("while the host does not answer the session waits on %+v, want %s", observation.WaitingOn, asked.ID)
		}
		recorded, announced, err := recordedWait(r, id)
		if err != nil || recorded == nil || recorded.ID != asked.ID || !announced {
			t.Fatalf("while the host does not answer the record is %+v announced=%v err=%v, want %s announced", recorded, announced, err, asked.ID)
		}
	}
}

// silentHost listens on a retiring host's socket that sorts before the
// others, accepts connections and never answers.
func silentHost(t *testing.T, fixture *claudehosttest.Fixture) {
	t.Helper()
	silent, err := net.Listen("unix", filepath.Join(fixture.Home, ".agenthail", "claude-host.0.sock"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { silent.Close() })
	go func() {
		var held []net.Conn
		defer func() {
			for _, conn := range held {
				conn.Close()
			}
		}()
		for {
			conn, err := silent.Accept()
			if err != nil {
				return
			}
			held = append(held, conn)
		}
	}()
}

// A stop reaches the retiring host that runs the session past a host that
// does not answer.
func TestAStopReachesASessionPastARetiringHostThatDoesNotAnswer(t *testing.T) {
	for _, closeIdle := range []bool{false, true} {
		t.Run(fmt.Sprintf("ifIdle=%v", closeIdle), func(t *testing.T) {
			fixture, session, _ := retiringRequest(t)
			silentHost(t, fixture)
			ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
			defer cancel()
			client := claudehost.NewClient(fixture.Home)
			close := client.Close
			if closeIdle {
				close = client.CloseIdle
			}
			err := close(ctx, session.ID)
			if closeIdle && claudehost.IsCode(err, "busy") {
				return
			}
			if err != nil {
				t.Fatalf("stop past a silent host = %v", err)
			}
			testkit.Eventually(t, "the session to close", 15*time.Second, func() bool {
				listCtx, cancel := context.WithTimeout(context.Background(), time.Second)
				defer cancel()
				listing, err := client.List(listCtx)
				if err != nil {
					return false
				}
				for _, listed := range listing.Sessions {
					if listed.SessionID == session.ID {
						return false
					}
				}
				return true
			})
		})
	}
}

// A request the host holds is answerable, and stays so once the daemon has
// recorded it.
func TestAHostRequestIsRecordedAsAnswerable(t *testing.T) {
	fixture := claudehosttest.New(t, "")
	ctx := context.Background()
	agents := filepath.Join(fixture.Home, "claude-agents")
	if err := os.WriteFile(agents, []byte("#!/bin/sh\necho '[]'\n"), 0700); err != nil {
		t.Fatal(err)
	}
	t.Setenv("AGENTHAIL_CLAUDE_BIN", agents)
	client, err := fixture.Manager(t, "1.0.0").Ensure(ctx)
	if err != nil {
		t.Fatal(err)
	}
	id := uuid.NewString()
	opened := fixture.Open(t, client, id)
	claude := claudesurface.NewClaude(nil, fixture.Home)
	session := hostedSession(t, claude, id)
	r := hostRegistry(t)
	if err := r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	d := newTestDaemon(t, r, []surface.Surface{claude})
	d.log = log.New(io.Discard, "", 0)
	fixture.Peer(t, opened.PID, "TOOL")
	var observed *surface.Waiting
	testkit.Eventually(t, "the session to wait on the request", 15*time.Second, func() bool {
		observation, err := d.observeTurn(ctx, claude, &session)
		if err != nil || observation.WaitingOn == nil {
			return false
		}
		observed = observation.WaitingOn
		return true
	})
	recorded, err := r.SessionWaiting(id)
	if err != nil || recorded == nil || !observed.Answerable || !recorded.Answerable || recorded.ID != observed.ID {
		t.Fatalf("observed %+v, recorded %+v, %v; want the host's request, answerable", observed, recorded, err)
	}
}

type syncLog struct {
	mu   sync.Mutex
	text strings.Builder
}

func (l *syncLog) Write(p []byte) (int, error) {
	l.mu.Lock()
	defer l.mu.Unlock()
	return l.text.Write(p)
}

func (l *syncLog) String() string {
	l.mu.Lock()
	defer l.mu.Unlock()
	return l.text.String()
}

func TestARetiringHostThatStopsAnsweringIsLoggedOnceAndFollowedUntilItExits(t *testing.T) {
	dir, err := os.MkdirTemp("", "rh")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { os.RemoveAll(dir) })
	socket := filepath.Join(dir, fmt.Sprintf("claude-host.%d.sock", os.Getpid()))
	listener, err := net.Listen("unix", socket)
	if err != nil {
		t.Fatal(err)
	}
	var answering atomic.Bool
	var dropped atomic.Int32
	var open sync.Map
	go func() {
		for {
			conn, err := listener.Accept()
			if err != nil {
				return
			}
			open.Store(conn, true)
			go func() {
				defer open.Delete(conn)
				defer conn.Close()
				line, err := bufio.NewReader(conn).ReadBytes('\n')
				if err != nil {
					return
				}
				if !answering.Load() {
					dropped.Add(1)
					return
				}
				var request struct {
					Method string `json:"method"`
				}
				_ = json.Unmarshal(line, &request)
				if request.Method == "hello" {
					fmt.Fprintf(conn, `{"id":1,"result":{"protocol":%d,"pid":%d}}`+"\n", claudehost.Protocol, os.Getpid())
					return
				}
				fmt.Fprint(conn, `{"id":1,"result":{"seq":0}}`+"\n")
				_, _ = io.Copy(io.Discard, conn)
			}()
		}
	}()

	d := newTestDaemon(t, hostRegistry(t), nil)
	logged := &syncLog{}
	d.log = log.New(logged, "", 0)
	followed := make(chan struct{})
	go func() {
		defer close(followed)
		d.watchRetiringClaudeHost(t.Context(), claudehost.Client{Socket: socket})
	}()
	testkit.Eventually(t, "the daemon to ask the silent host three times", 15*time.Second, func() bool { return dropped.Load() >= 3 })
	if lines := strings.Count(logged.String(), "is not answering"); lines != 1 || strings.Contains(logged.String(), "has exited") {
		t.Fatalf("log = %q, want the silence logged once and no exit", logged.String())
	}

	answering.Store(true)
	testkit.Eventually(t, "the host answering again to be logged", 15*time.Second, func() bool { return strings.Contains(logged.String(), "answers again") })

	listener.Close()
	open.Range(func(conn, _ any) bool {
		conn.(net.Conn).Close()
		return true
	})
	select {
	case <-followed:
	case <-time.After(15 * time.Second):
		t.Fatal("the daemon kept following the retiring host after its socket went away")
	}
	if got := logged.String(); strings.Count(got, "is not answering") != 1 || strings.Count(got, "answers again") != 1 || !strings.Contains(got, "has exited") {
		t.Fatalf("log = %q, want one silence, one recovery and the exit", got)
	}
}

// A retiring host past its drain grace closes a session whose background task
// still runs; the daemon queues the host's notice of what stopped for that
// session, which resumes it on the current host. The grace runs from the
// retire, so a request the session waits on holds it on the retiring host
// until the daemon follows that host; however long the new host takes to
// start, the session cannot retire until the request is answered.
func TestASessionMovedOffARetiringHostIsToldWhichBackgroundTasksStopped(t *testing.T) {
	t.Setenv("AGENTHAIL_CLAUDE_HOST_DRAIN_GRACE_MS", "2000")
	fixture := claudehosttest.New(t, "")
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	client, err := fixture.Manager(t, "1.0.0").Ensure(ctx)
	if err != nil {
		t.Fatal(err)
	}
	id := uuid.NewString()
	fixture.Open(t, client, id)
	task := uuid.NewString()
	if _, err := client.Send(ctx, claudehost.SendRequest{SessionID: id, UUID: task, Text: "BACKGROUND 60000"}); err != nil {
		t.Fatal(err)
	}
	testkit.Eventually(t, "the turn that starts the task", 15*time.Second, func() bool { return len(fixture.Turns(t, id)) == 1 })
	if _, err := client.Send(ctx, claudehost.SendRequest{SessionID: id, UUID: uuid.NewString(), Text: "TOOL"}); err != nil {
		t.Fatal(err)
	}
	var request claudehost.Request
	testkit.Eventually(t, "the request", 15*time.Second, func() bool {
		listing, err := client.List(ctx)
		if err != nil {
			return false
		}
		for _, session := range listing.Sessions {
			if session.SessionID == id && len(session.Requests) == 1 {
				request = session.Requests[0]
				return true
			}
		}
		return false
	})
	r := hostRegistry(t)
	if err := r.RecordObservedSession(surface.Session{ID: id, Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeHost, Status: surface.StatusIdle}); err != nil {
		t.Fatal(err)
	}
	d := newTestDaemon(t, r, nil)
	if client, err = fixture.Manager(t, "1.1.0").Ensure(ctx); err != nil {
		t.Fatal(err)
	}
	retiring := client.Retiring()
	if len(retiring) != 1 {
		t.Fatalf("retiring hosts = %v, want the old one", retiring)
	}
	for drained := false; !drained; {
		select {
		case <-d.catalogNudge:
		default:
			drained = true
		}
	}
	followed := make(chan struct{})
	go func() {
		defer close(followed)
		d.watchRetiringClaudeHost(ctx, retiring[0])
	}()
	select {
	case <-d.catalogNudge:
	case <-time.After(10 * time.Second):
		t.Fatal("the daemon did not follow the retiring host's events")
	}
	if _, err := client.Respond(ctx, id, request.RequestID, claudehost.Decision{Behavior: "allow"}); err != nil {
		t.Fatal(err)
	}
	select {
	case <-followed:
	case <-time.After(20 * time.Second):
		t.Fatal("the retiring host still serves the session past its drain grace")
	}
	if count := r.QueueCount(id); count != 1 {
		t.Fatalf("queued for the session = %d, want the notice", count)
	}
	item, err := r.QueueItem(1, nil)
	if err != nil {
		t.Fatal(err)
	}
	if item.SourceSessionID != surface.SystemSessionID || !strings.Contains(item.Message, "stopped these background tasks") || !strings.Contains(item.Message, "task-"+task) {
		t.Fatalf("queued = %+v, want Agenthail's notice naming the stopped task", item)
	}
}

func TestTheDaemonAsksARetiringHostOnceToReconnectItsSessionsAgenthailTools(t *testing.T) {
	dir, err := os.MkdirTemp("", "rc")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { os.RemoveAll(dir) })
	socket := filepath.Join(dir, fmt.Sprintf("claude-host.%d.sock", os.Getpid()))
	listener, err := net.Listen("unix", socket)
	if err != nil {
		t.Fatal(err)
	}
	var hellos, reconnects atomic.Int32
	var open sync.Map
	go func() {
		for {
			conn, err := listener.Accept()
			if err != nil {
				return
			}
			open.Store(conn, true)
			go func() {
				defer open.Delete(conn)
				defer conn.Close()
				line, err := bufio.NewReader(conn).ReadBytes('\n')
				if err != nil {
					return
				}
				var request struct {
					Method string `json:"method"`
				}
				_ = json.Unmarshal(line, &request)
				switch request.Method {
				case "hello":
					hellos.Add(1)
					fmt.Fprintf(conn, `{"id":1,"result":{"protocol":%d,"pid":%d}}`+"\n", claudehost.Protocol, os.Getpid())
				case "reconnectAgenthail":
					reconnects.Add(1)
					fmt.Fprint(conn, `{"id":1,"result":{"reconnected":["11111111-1111-4111-8111-111111111111"],"failed":[]}}`+"\n")
				default:
					fmt.Fprint(conn, `{"id":1,"result":{"seq":0}}`+"\n")
				}
			}()
		}
	}()

	d := newTestDaemon(t, hostRegistry(t), nil)
	logged := &syncLog{}
	d.log = log.New(logged, "", 0)
	ctx, cancel := context.WithCancel(t.Context())
	followed := make(chan struct{})
	go func() {
		defer close(followed)
		d.watchRetiringClaudeHost(ctx, claudehost.Client{Socket: socket})
	}()
	testkit.Eventually(t, "the reconnect to be logged", 15*time.Second, func() bool {
		return strings.Contains(logged.String(), "reconnected the agenthail tools")
	})
	testkit.Eventually(t, "the daemon to keep following the host", 15*time.Second, func() bool { return hellos.Load() >= 3 })
	if got := reconnects.Load(); got != 1 {
		t.Fatalf("reconnectAgenthail calls = %d over %d hellos, want 1", got, hellos.Load())
	}
	cancel()
	listener.Close()
	open.Range(func(conn, _ any) bool {
		conn.(net.Conn).Close()
		return true
	})
	<-followed
}

func TestTheDaemonRetriesAReconnectThatFailedUntilTheHostReportsItDone(t *testing.T) {
	retry := claudeHostReconnectRetry
	claudeHostReconnectRetry = 5 * time.Millisecond
	t.Cleanup(func() { claudeHostReconnectRetry = retry })
	dir, err := os.MkdirTemp("", "rr")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { os.RemoveAll(dir) })
	socket := filepath.Join(dir, fmt.Sprintf("claude-host.%d.sock", os.Getpid()))
	listener, err := net.Listen("unix", socket)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { listener.Close() })
	var reconnects atomic.Int32
	go func() {
		for {
			conn, err := listener.Accept()
			if err != nil {
				return
			}
			go func() {
				defer conn.Close()
				if _, err := bufio.NewReader(conn).ReadBytes('\n'); err != nil {
					return
				}
				switch n := reconnects.Add(1); {
				case n%2 == 1 && n < 12:
					fmt.Fprint(conn, `{"id":1,"result":{"reconnected":[],"failed":[{"id":"11111111-1111-4111-8111-111111111111","error":"still refused"}]}}`+"\n")
				case n < 12:
					fmt.Fprint(conn, `{"id":1,"error":{"code":"unavailable","message":"busy"}}`+"\n")
				default:
					fmt.Fprint(conn, `{"id":1,"result":{"reconnected":["11111111-1111-4111-8111-111111111111"],"failed":[]}}`+"\n")
				}
			}()
		}
	}()

	d := newTestDaemon(t, hostRegistry(t), nil)
	logged := &syncLog{}
	d.log = log.New(logged, "", 0)
	d.reconnectClaudeMCP(t.Context(), claudehost.Client{Socket: socket})
	if got := reconnects.Load(); got != 12 {
		t.Fatalf("reconnectAgenthail calls = %d, want 12: failed sessions and failed calls are retried for as long as they last, and success ends it", got)
	}
	if got := logged.String(); !strings.Contains(got, "reconnected the agenthail tools") || strings.Count(got, "trying again") != 1 {
		t.Fatalf("log = %q, want the first failure once and then the reconnect", got)
	}
}

type fakeReconnectHost struct {
	socket   string
	listener net.Listener
	hellos   atomic.Int32
	calls    atomic.Int32
	succeed  atomic.Bool
}

func startFakeReconnectHost(t *testing.T, dir, name string) *fakeReconnectHost {
	t.Helper()
	host := &fakeReconnectHost{socket: filepath.Join(dir, name)}
	listener, err := net.Listen("unix", host.socket)
	if err != nil {
		t.Fatal(err)
	}
	host.listener = listener
	t.Cleanup(func() { listener.Close() })
	go func() {
		for {
			conn, err := listener.Accept()
			if err != nil {
				return
			}
			go func() {
				defer conn.Close()
				line, err := bufio.NewReader(conn).ReadBytes('\n')
				if err != nil {
					return
				}
				var request struct {
					Method string `json:"method"`
				}
				_ = json.Unmarshal(line, &request)
				switch request.Method {
				case "hello":
					host.hellos.Add(1)
					fmt.Fprintf(conn, `{"id":1,"result":{"protocol":%d,"pid":%d}}`+"\n", claudehost.Protocol, os.Getpid())
				case "reconnectAgenthail":
					host.calls.Add(1)
					if host.succeed.Load() {
						fmt.Fprint(conn, `{"id":1,"result":{"reconnected":[],"failed":[]}}`+"\n")
					} else {
						fmt.Fprint(conn, `{"id":1,"error":{"code":"unavailable","message":"busy"}}`+"\n")
					}
				default:
					fmt.Fprint(conn, `{"id":1,"result":{"seq":0}}`+"\n")
				}
			}()
		}
	}()
	return host
}

func TestARetiringWatcherStopsItsReconnectAsSoonAsTheHostIsGone(t *testing.T) {
	retry := claudeHostReconnectRetry
	claudeHostReconnectRetry = time.Minute
	t.Cleanup(func() { claudeHostReconnectRetry = retry })
	dir, err := os.MkdirTemp("", "rg")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { os.RemoveAll(dir) })
	host := startFakeReconnectHost(t, dir, fmt.Sprintf("claude-host.%d.sock", os.Getpid()))
	d := newTestDaemon(t, hostRegistry(t), nil)
	d.log = log.New(&syncLog{}, "", 0)
	followed := make(chan struct{})
	go func() {
		defer close(followed)
		d.watchRetiringClaudeHost(t.Context(), claudehost.Client{Socket: host.socket})
	}()
	testkit.Eventually(t, "the first reconnect to fail", 15*time.Second, func() bool { return host.calls.Load() == 1 })
	host.listener.Close()
	os.Remove(host.socket)
	select {
	case <-followed:
	case <-time.After(15 * time.Second):
		t.Fatal("the watcher waited out its reconnect's backoff after the host was gone")
	}
}

func TestANewCurrentHostPIDEndsTheReconnectStartedForTheOldOne(t *testing.T) {
	retry := claudeHostReconnectRetry
	claudeHostReconnectRetry = 5 * time.Millisecond
	t.Cleanup(func() { claudeHostReconnectRetry = retry })
	dir, err := os.MkdirTemp("", "rp")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { os.RemoveAll(dir) })
	old := startFakeReconnectHost(t, dir, "old.sock")
	replacement := startFakeReconnectHost(t, dir, "new.sock")
	replacement.succeed.Store(true)
	d := newTestDaemon(t, hostRegistry(t), nil)
	d.log = log.New(&syncLog{}, "", 0)
	var watchers sync.WaitGroup
	reconnect := d.reconnectEachHostPID(t.Context(), &watchers)
	reconnect(100, claudehost.Client{Socket: old.socket})
	reconnect(100, claudehost.Client{Socket: old.socket})
	testkit.Eventually(t, "the old host's reconnect to be retrying", 15*time.Second, func() bool { return old.calls.Load() >= 3 })
	reconnect(200, claudehost.Client{Socket: replacement.socket})
	testkit.Eventually(t, "the replacement to be reconnected", 15*time.Second, func() bool { return replacement.calls.Load() == 1 })
	stopped := old.calls.Load()
	time.Sleep(300 * time.Millisecond)
	if got := old.calls.Load(); got > stopped+1 {
		t.Fatalf("the old host's reconnect kept going after a new pid: %d calls, then %d", stopped, got)
	}
	watchers.Wait()
	if got := replacement.calls.Load(); got != 1 {
		t.Fatalf("replacement got %d reconnect calls, want 1", got)
	}
}

type stubFollowedHost struct {
	listener   net.Listener
	subscribed chan struct{}
	ended      chan struct{}
}

func startStubFollowedHost(t *testing.T, socket string, pid int) *stubFollowedHost {
	t.Helper()
	listener, err := net.Listen("unix", socket)
	if err != nil {
		t.Fatal(err)
	}
	host := &stubFollowedHost{listener: listener, subscribed: make(chan struct{}, 8), ended: make(chan struct{}, 8)}
	var conns sync.WaitGroup
	t.Cleanup(func() {
		listener.Close()
		conns.Wait()
	})
	go func() {
		for {
			conn, err := listener.Accept()
			if err != nil {
				return
			}
			context.AfterFunc(t.Context(), func() { conn.Close() })
			conns.Go(func() {
				defer conn.Close()
				reader := bufio.NewReader(conn)
				subscribed := false
				for {
					line, err := reader.ReadBytes('\n')
					if err != nil {
						if subscribed {
							host.ended <- struct{}{}
						}
						return
					}
					var call struct {
						ID     int    `json:"id"`
						Method string `json:"method"`
					}
					_ = json.Unmarshal(line, &call)
					switch call.Method {
					case "hello":
						fmt.Fprintf(conn, `{"id":%d,"result":{"protocol":3,"hostVersion":"test","pid":%d}}`+"\n", call.ID, pid)
					case "subscribe":
						fmt.Fprintf(conn, `{"id":%d,"result":{"seq":0,"gap":false}}`+"\n", call.ID)
						subscribed = true
						host.subscribed <- struct{}{}
					}
				}
			})
		}
	}()
	return host
}

func TestTheRequestWatcherMovesToTheCurrentHostWhenAnUpdatedOldHostKeptItsSubscription(t *testing.T) {
	home, err := os.MkdirTemp("", "rf")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { os.RemoveAll(home) })
	if err := os.MkdirAll(filepath.Join(home, ".agenthail"), 0o700); err != nil {
		t.Fatal(err)
	}
	socket := claudehost.SocketPath(home)
	old := startStubFollowedHost(t, socket, 100)
	d := newTestDaemon(t, hostRegistry(t), nil)
	d.log = log.New(&syncLog{}, "", 0)
	d.SetClaudeHost(&claudehost.Manager{Home: home})
	ctx, cancel := context.WithCancel(t.Context())
	watched := make(chan struct{})
	go func() {
		defer close(watched)
		d.watchClaudeHostRequests(ctx)
	}()
	defer func() {
		cancel()
		<-watched
	}()
	select {
	case <-old.subscribed:
	case <-time.After(10 * time.Second):
		t.Fatal("the watcher did not subscribe to the running host")
	}

	old.listener.Close()
	current := startStubFollowedHost(t, socket, 200)
	select {
	case <-current.subscribed:
		t.Fatal("the stub old host handed the watcher on; it must keep it, as a host that retired mid-subscribe does")
	case <-time.After(claudeHostWatchRetryWait + 500*time.Millisecond):
	}
	d.followCurrentClaudeHost(t.Context())
	select {
	case <-current.subscribed:
	case <-time.After(10 * time.Second):
		t.Fatal("the watcher stayed on the old host after the check found pid 200 running")
	}
	select {
	case <-old.ended:
	case <-time.After(5 * time.Second):
		t.Fatal("the watcher kept its subscription to the old host")
	}
	d.followCurrentClaudeHost(t.Context())
	select {
	case <-current.ended:
		t.Fatal("the check dropped the watcher's subscription to the current host")
	case <-time.After(claudeHostWatchRetryWait + 500*time.Millisecond):
	}
}
