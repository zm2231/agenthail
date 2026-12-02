package daemon

import (
	"bytes"
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/http/httptest"
	"reflect"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/registry/registrytest"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/surfacetest"
	"github.com/zm2231/agenthail/internal/testkit"
)

const e2eToken = "e2e-token"

type scriptedSession struct {
	status    surface.SessionStatus
	completed string
	reply     string
}

type deliveredMessage struct {
	sessionID string
	text      string
	model     string
	source    string
	steered   bool
}

type scriptedAgent struct {
	mu         sync.Mutex
	sessions   map[string]*scriptedSession
	sendErr    map[string]error
	senderErr  map[string]error
	observeErr map[string]error
	attempts   map[string]int
	refuse     map[string]bool
	delivered  []deliveredMessage
	turn       int
}

func newScriptedAgent(ids ...string) *scriptedAgent {
	agent := &scriptedAgent{sessions: map[string]*scriptedSession{}, sendErr: map[string]error{}, senderErr: map[string]error{}, observeErr: map[string]error{}, attempts: map[string]int{}, refuse: map[string]bool{}}
	for _, id := range ids {
		agent.sessions[id] = &scriptedSession{status: surface.StatusIdle}
	}
	return agent
}

func (a *scriptedAgent) session(id string) surface.Session {
	return surface.Session{ID: id, Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusIdle, Source: "vscode", Transport: "desktop"}
}

func (a *scriptedAgent) setStatus(id string, status surface.SessionStatus) {
	a.mu.Lock()
	defer a.mu.Unlock()
	a.sessions[id].status = status
}

func (a *scriptedAgent) complete(id, turnID, reply string) {
	a.mu.Lock()
	defer a.mu.Unlock()
	a.sessions[id].status = surface.StatusIdle
	a.sessions[id].completed = turnID
	a.sessions[id].reply = reply
}

func (a *scriptedAgent) failSends(id string, err error) {
	a.mu.Lock()
	defer a.mu.Unlock()
	if err == nil {
		delete(a.sendErr, id)
		return
	}
	a.sendErr[id] = err
}

func (a *scriptedAgent) failSendsFrom(sender string, err error) {
	a.mu.Lock()
	defer a.mu.Unlock()
	if err == nil {
		delete(a.senderErr, sender)
		return
	}
	a.senderErr[sender] = err
}

// refuseSends makes the provider report the target busy at send time even
// though observation shows it idle.
func (a *scriptedAgent) refuseSends(id string, refuse bool) {
	a.mu.Lock()
	defer a.mu.Unlock()
	a.refuse[id] = refuse
}

func (a *scriptedAgent) failObservation(id string, err error) {
	a.mu.Lock()
	defer a.mu.Unlock()
	if err == nil {
		delete(a.observeErr, id)
		return
	}
	a.observeErr[id] = err
}

func (a *scriptedAgent) attemptsFor(id string) int {
	a.mu.Lock()
	defer a.mu.Unlock()
	return a.attempts[id]
}

func (a *scriptedAgent) deliveredTo(id string) []deliveredMessage {
	a.mu.Lock()
	defer a.mu.Unlock()
	var result []deliveredMessage
	for _, message := range a.delivered {
		if message.sessionID == id {
			result = append(result, message)
		}
	}
	return result
}

func (a *scriptedAgent) Name() surface.SurfaceKind { return surface.KindCodex }

func (a *scriptedAgent) RuntimeKinds() []surface.RuntimeKind {
	return surfacetest.RuntimeKinds(a.Name())
}

func (a *scriptedAgent) List(context.Context) ([]surface.Session, error) {
	a.mu.Lock()
	defer a.mu.Unlock()
	result := make([]surface.Session, 0, len(a.sessions))
	for id := range a.sessions {
		result = append(result, a.session(id))
	}
	return result, nil
}

func (a *scriptedAgent) Resolve(_ context.Context, id string) (*surface.Session, error) {
	a.mu.Lock()
	defer a.mu.Unlock()
	if _, ok := a.sessions[id]; !ok {
		return nil, fmt.Errorf("session %s not found", id)
	}
	session := a.session(id)
	return &session, nil
}

func (a *scriptedAgent) Observe(_ context.Context, session *surface.Session) (*surface.TurnObservation, error) {
	a.mu.Lock()
	defer a.mu.Unlock()
	if err := a.observeErr[session.ID]; err != nil {
		return nil, err
	}
	state, ok := a.sessions[session.ID]
	if !ok {
		return nil, fmt.Errorf("session %s not found", session.ID)
	}
	observation := &surface.TurnObservation{Status: state.status, CompletedTurnID: state.completed}
	if state.status == surface.StatusBusy {
		observation.ActiveTurnID = "active-" + session.ID
	}
	if state.completed != "" {
		observation.Reply = &surface.ReplyResult{Text: state.reply, Done: true}
	}
	return observation, nil
}

func (a *scriptedAgent) ReadCompletions(_ context.Context, session *surface.Session, cursor string) (surface.CompletionBatch, error) {
	a.mu.Lock()
	defer a.mu.Unlock()
	state, ok := a.sessions[session.ID]
	if !ok {
		return surface.CompletionBatch{}, fmt.Errorf("session %s not found", session.ID)
	}
	var events []surface.Completion
	if cursor != "" && state.completed != "" && cursor != state.completed {
		events = append(events, surface.Completion{CompletedAt: time.Now(), ID: state.completed, Text: state.reply})
	}
	if state.completed == "" {
		return surface.CompletionBatch{Cursor: "baseline", Events: events}, nil
	}
	return surface.CompletionBatch{Cursor: state.completed, Events: events}, nil
}

func (a *scriptedAgent) accept(sessionID, message string, options surface.SendOptions, steered bool) (*surface.SendResult, error) {
	a.mu.Lock()
	defer a.mu.Unlock()
	a.attempts[sessionID]++
	if err := a.sendErr[sessionID]; errors.Is(err, errEmptyResult) {
		return nil, nil
	} else if err != nil {
		return nil, err
	}
	if err := a.senderErr[options.SourceSessionID]; err != nil {
		return nil, err
	}
	state, ok := a.sessions[sessionID]
	if !ok {
		return nil, surface.DeliveryTerminal(fmt.Errorf("session %s not found", sessionID), surface.DeliveryTargetMissing)
	}
	if (state.status != surface.StatusIdle || a.refuse[sessionID]) && !steered {
		return &surface.SendResult{Accepted: false}, nil
	}
	a.turn++
	a.delivered = append(a.delivered, deliveredMessage{sessionID: sessionID, text: message, model: options.Model, source: options.SourceSessionID, steered: steered})
	return &surface.SendResult{UUID: fmt.Sprintf("turn-%d", a.turn), Accepted: true}, nil
}

func (a *scriptedAgent) Send(ctx context.Context, session *surface.Session, message string) (*surface.SendResult, error) {
	return a.accept(session.ID, message, surface.SendOptions{SourceSessionID: surface.SourceSessionID(ctx)}, false)
}

func (a *scriptedAgent) SendWithOptions(ctx context.Context, session *surface.Session, message string, options surface.SendOptions) (*surface.SendResult, error) {
	options.SourceSessionID = surface.SourceSessionID(ctx)
	return a.accept(session.ID, message, options, false)
}

func (a *scriptedAgent) Steer(ctx context.Context, session *surface.Session, message string) error {
	_, err := a.accept(session.ID, message, surface.SendOptions{SourceSessionID: surface.SourceSessionID(ctx)}, true)
	return err
}

func (a *scriptedAgent) Reply(context.Context, *surface.Session, int) (*surface.ReplyResult, error) {
	return nil, errors.New("not scripted")
}
func (a *scriptedAgent) Tail(context.Context, *surface.Session, int) ([]surface.Exchange, error) {
	return nil, nil
}
func (a *scriptedAgent) Stream(context.Context, *surface.Session, string, func(surface.StreamEvent), time.Duration) error {
	return errors.New("not scripted")
}
func (a *scriptedAgent) GoalSet(context.Context, *surface.Session, string) error { return nil }
func (a *scriptedAgent) GoalClear(context.Context, *surface.Session) error       { return nil }
func (a *scriptedAgent) GoalGet(context.Context, *surface.Session) (*surface.GoalState, error) {
	return nil, nil
}
func (a *scriptedAgent) Compact(context.Context, *surface.Session) error { return nil }
func (a *scriptedAgent) Model(context.Context, *surface.Session, string) (string, error) {
	return "", nil
}
func (a *scriptedAgent) Interrupt(context.Context, *surface.Session) error { return nil }
func (a *scriptedAgent) Capabilities() surface.Capabilities {
	return surface.Capabilities{Send: true, Reply: true, Steer: true, Model: true}
}

type runningDaemon struct {
	t      *testing.T
	agent  *scriptedAgent
	server *httptest.Server
	store  *registry.Registry
	daemon *Daemon
}

func startRunningDaemon(t *testing.T, agent *scriptedAgent) *runningDaemon {
	t.Helper()
	t.Setenv("HOME", t.TempDir())
	store, err := registry.Open(registrytest.Path(t))
	if err != nil {
		t.Fatal(err)
	}
	for id := range agent.sessions {
		if err := store.RecordObservedSession(agent.session(id)); err != nil {
			t.Fatal(err)
		}
	}
	d := newTestDaemon(t, store, []surface.Surface{agent})
	d.pollInterval = 10 * time.Millisecond
	server := httptest.NewServer(d.dashboardHandler(&dashboardServer{token: e2eToken}))
	ctx, cancel := context.WithCancel(context.Background())
	stopped := make(chan struct{})
	go func() {
		defer close(stopped)
		_ = d.Run(ctx)
	}()
	t.Cleanup(func() {
		cancel()
		<-stopped
		server.Close()
		store.Close()
	})
	return &runningDaemon{t: t, agent: agent, server: server, store: store}
}

func (h *runningDaemon) request(method, path string, body any) (int, []byte) {
	h.t.Helper()
	var reader *bytes.Reader
	if body != nil {
		encoded, err := json.Marshal(body)
		if err != nil {
			h.t.Fatal(err)
		}
		reader = bytes.NewReader(encoded)
	} else {
		reader = bytes.NewReader(nil)
	}
	request, err := http.NewRequest(method, h.server.URL+path, reader)
	if err != nil {
		h.t.Fatal(err)
	}
	request.Header.Set("Authorization", "Bearer "+e2eToken)
	request.Header.Set("Content-Type", "application/json")
	response, err := http.DefaultClient.Do(request)
	if err != nil {
		h.t.Fatal(err)
	}
	defer response.Body.Close()
	var buffer bytes.Buffer
	if _, err := buffer.ReadFrom(response.Body); err != nil {
		h.t.Fatal(err)
	}
	return response.StatusCode, buffer.Bytes()
}

func (h *runningDaemon) action(body map[string]any) map[string]any {
	h.t.Helper()
	status, payload := h.request(http.MethodPost, "/api/v1/actions", body)
	if status != http.StatusOK {
		h.t.Fatalf("action %v status=%d body=%s", body["action"], status, payload)
	}
	var decoded map[string]any
	if err := json.Unmarshal(payload, &decoded); err != nil {
		h.t.Fatalf("action %v body=%s: %v", body["action"], payload, err)
	}
	return decoded
}

func (h *runningDaemon) receipt(body map[string]any) map[string]any {
	h.t.Helper()
	response := h.action(body)
	result, ok := response["result"].(map[string]any)
	if !ok {
		h.t.Fatalf("action %v returned no receipt: %v", body["action"], response)
	}
	return result
}

func (h *runningDaemon) queue() []dashboardQueue {
	h.t.Helper()
	return h.queueAt("/api/v1/queue")
}

func (h *runningDaemon) queueAt(path string) []dashboardQueue {
	h.t.Helper()
	status, payload := h.request(http.MethodGet, path, nil)
	if status != http.StatusOK {
		h.t.Fatalf("queue status=%d body=%s", status, payload)
	}
	var decoded struct {
		Items []dashboardQueue `json:"items"`
	}
	if err := json.Unmarshal(payload, &decoded); err != nil {
		h.t.Fatal(err)
	}
	return decoded.Items
}

func (h *runningDaemon) relays() []dashboardRelay {
	h.t.Helper()
	status, payload := h.request(http.MethodGet, "/api/v1/snapshot", nil)
	if status != http.StatusOK {
		h.t.Fatalf("snapshot status=%d body=%s", status, payload)
	}
	var decoded struct {
		Relays []dashboardRelay `json:"relays"`
	}
	if err := json.Unmarshal(payload, &decoded); err != nil {
		h.t.Fatal(err)
	}
	return decoded.Relays
}

// awaitQueueItem waits for the queue item to reach the state want describes.
// The daemon records an attempt's outcome after the target has seen the
// attempt, so the row can still be inflight just after the target saw it.
func (h *runningDaemon) awaitQueueItem(id int64, what string, want func(dashboardQueue) bool) {
	h.t.Helper()
	var item dashboardQueue
	deadline := time.Now().Add(5 * time.Second)
	for item = h.queueItem(id); !want(item); item = h.queueItem(id) {
		if time.Now().After(deadline) {
			h.t.Fatalf("timed out waiting for %s: queue item=%+v", what, item)
		}
		time.Sleep(10 * time.Millisecond)
	}
}

func delivered(item dashboardQueue) bool {
	return item.Historical && item.Evidence == surface.EvidenceDelivered
}

func (h *runningDaemon) queueItem(id int64) dashboardQueue {
	h.t.Helper()
	items := h.queueAt(fmt.Sprintf("/api/v1/queue?id=%d", id))
	if len(items) != 1 {
		h.t.Fatalf("queue item %d not found: %+v", id, items)
	}
	return items[0]
}

// execStore edits the daemon's registry file directly, standing in for time
// passing.
func (h *runningDaemon) execStore(query string, args ...any) {
	h.t.Helper()
	db, err := sql.Open("sqlite", h.store.Path()+"?_pragma=busy_timeout(15000)")
	if err != nil {
		h.t.Fatal(err)
	}
	defer db.Close()
	if _, err := db.Exec(query, args...); err != nil {
		h.t.Fatal(err)
	}
}

func (h *runningDaemon) ageQueueItem(id int64, age time.Duration) {
	h.t.Helper()
	stamp := time.Now().UTC().Add(-age).Format("2006-01-02 15:04:05")
	h.execStore(`UPDATE message_queue SET queued_at=?,updated_at=? WHERE id=?`, stamp, stamp, id)
}

// makeQueueItemAvailable ends the item's backoff once its last attempt is
// recorded; ending it earlier would be overwritten by that attempt's backoff.
func (h *runningDaemon) makeQueueItemAvailable(id int64) {
	h.t.Helper()
	h.awaitQueueItem(id, "the last attempt recorded", func(item dashboardQueue) bool { return item.Status == "pending" })
	h.execStore(`UPDATE message_queue SET available_at_ms=0 WHERE id=? AND status='pending'`, id)
}

func settle() { time.Sleep(150 * time.Millisecond) }

func queueID(t *testing.T, receipt map[string]any) int64 {
	t.Helper()
	value, ok := receipt["queueId"].(float64)
	if !ok || value == 0 {
		t.Fatalf("receipt has no queueId: %v", receipt)
	}
	return int64(value)
}

func TestSendToIdleSessionDeliversOnce(t *testing.T) {
	agent := newScriptedAgent("target")
	h := startRunningDaemon(t, agent)
	receipt := h.receipt(map[string]any{"action": "send", "sessionId": "target", "message": "run the build"})
	if receipt["evidence"] != string(surface.EvidenceDelivered) {
		t.Fatalf("receipt=%v", receipt)
	}
	settle()
	if got := agent.deliveredTo("target"); len(got) != 1 || got[0].text != surface.CLILabel+"run the build" {
		t.Fatalf("delivered=%+v", got)
	}
}

func TestBusySessionQueuesThenRunLoopDeliversOnceWithOptions(t *testing.T) {
	agent := newScriptedAgent("sender", "target")
	agent.setStatus("target", surface.StatusBusy)
	h := startRunningDaemon(t, agent)
	receipt := h.receipt(map[string]any{"action": "send", "sessionId": "target", "sourceSessionId": "sender", "model": "gpt-test", "message": "after this turn"})
	if receipt["evidence"] != string(surface.EvidenceQueued) {
		t.Fatalf("receipt=%v", receipt)
	}
	id := queueID(t, receipt)
	settle()
	if item := h.queueItem(id); item.Historical || len(agent.deliveredTo("target")) != 0 {
		t.Fatalf("busy target received the queued message early: item=%+v", item)
	}
	agent.setStatus("target", surface.StatusIdle)
	testkit.Eventually(t, "queued delivery", 5*time.Second, func() bool { return len(agent.deliveredTo("target")) > 0 })
	settle()
	got := agent.deliveredTo("target")
	if len(got) != 1 || got[0].text != "after this turn" || got[0].model != "gpt-test" || got[0].source != "sender" {
		t.Fatalf("delivered=%+v", got)
	}
	h.awaitQueueItem(id, "the delivery recorded", delivered)
}

func TestQueuedMessageToLongBusySessionStaysPendingThenDeliversOnce(t *testing.T) {
	agent := newScriptedAgent("sender", "target")
	agent.setStatus("target", surface.StatusBusy)
	h := startRunningDaemon(t, agent)
	id := queueID(t, h.receipt(map[string]any{"action": "send", "sessionId": "target", "sourceSessionId": "sender", "message": "report after a long turn"}))
	h.ageQueueItem(id, 3*time.Hour)
	settle()
	item := h.queueItem(id)
	if item.Status != "pending" || item.Historical || item.Evidence != surface.EvidenceQueued || len(agent.deliveredTo("target")) != 0 {
		t.Fatalf("held item=%+v delivered=%+v", item, agent.deliveredTo("target"))
	}
	if queuedAt, err := time.Parse(time.RFC3339Nano, item.QueuedAt); err != nil || time.Since(queuedAt) < 3*time.Hour {
		t.Fatalf("queuedAt=%q err=%v", item.QueuedAt, err)
	}
	agent.setStatus("target", surface.StatusIdle)
	testkit.Eventually(t, "held delivery", 5*time.Second, func() bool { return len(agent.deliveredTo("target")) > 0 })
	settle()
	if got := agent.deliveredTo("target"); len(got) != 1 || got[0].text != "(sent 3 h ago) report after a long turn" {
		t.Fatalf("delivered=%+v", got)
	}
	h.awaitQueueItem(id, "the delivery recorded", delivered)
	if notices := agent.deliveredTo("sender"); len(notices) != 0 {
		t.Fatalf("sender notices=%+v", notices)
	}
}

func TestBusyRefusalNeverExhaustsTheQueuedMessage(t *testing.T) {
	agent := newScriptedAgent("target")
	agent.setStatus("target", surface.StatusBusy)
	h := startRunningDaemon(t, agent)
	id := queueID(t, h.receipt(map[string]any{"action": "send", "sessionId": "target", "message": "keep trying"}))
	agent.refuseSends("target", true)
	agent.setStatus("target", surface.StatusIdle)
	for attempt := 2; attempt <= maxDeliveryAttempts+3; attempt++ {
		if attempt > 2 {
			h.makeQueueItemAvailable(id)
		}
		testkit.Eventually(t, fmt.Sprintf("refused attempt %d", attempt), 5*time.Second, func() bool { return agent.attemptsFor("target") >= attempt })
	}
	h.awaitQueueItem(id, "the refused item back in the queue", func(item dashboardQueue) bool {
		return item.Status == "pending" && !item.Historical && item.Evidence == surface.EvidenceQueued && item.Attempts == 0
	})
	agent.refuseSends("target", false)
	agent.failSends("target", errors.New("transport closed"))
	refused := agent.attemptsFor("target")
	h.makeQueueItemAvailable(id)
	testkit.Eventually(t, "one real delivery error", 5*time.Second, func() bool { return agent.attemptsFor("target") > refused })
	h.awaitQueueItem(id, "one counted attempt after the real error", func(item dashboardQueue) bool {
		return item.Status == "pending" && item.Attempts == 1
	})
	agent.failSends("target", nil)
	h.makeQueueItemAvailable(id)
	testkit.Eventually(t, "delivery after refusals", 5*time.Second, func() bool { return len(agent.deliveredTo("target")) > 0 })
	settle()
	if got := agent.deliveredTo("target"); len(got) != 1 {
		t.Fatalf("delivered=%+v", got)
	}
}

func TestUnknownQueuedOutcomeIsDeadLetteredAndNeverResent(t *testing.T) {
	for name, sendErr := range map[string]error{
		"outcome unknown": surface.DeliveryOutcomeUnknown(errors.New("connection dropped after write")),
		"empty result":    nil,
	} {
		t.Run(name, func(t *testing.T) {
			agent := newScriptedAgent("target")
			agent.setStatus("target", surface.StatusBusy)
			h := startRunningDaemon(t, agent)
			id := queueID(t, h.receipt(map[string]any{"action": "send", "sessionId": "target", "message": "maybe delivered"}))
			if sendErr != nil {
				agent.failSends("target", sendErr)
			} else {
				agent.failSends("target", errEmptyResult)
			}
			agent.setStatus("target", surface.StatusIdle)
			testkit.Eventually(t, "dead-lettered queue item", 5*time.Second, func() bool { return h.queueItem(id).Status == "dead" })
			settle()
			if item := h.queueItem(id); item.Evidence != surface.EvidenceUnknown {
				t.Fatalf("queue item=%+v", item)
			}
			if attempts := agent.attemptsFor("target"); attempts != 2 {
				t.Fatalf("attempts=%d, want the initial busy attempt plus exactly one queued attempt", attempts)
			}
		})
	}
}

var errEmptyResult = errors.New("empty result")

func TestTerminalQueuedFailureAsksTheSenderOnce(t *testing.T) {
	agent := newScriptedAgent("sender", "target")
	agent.setStatus("target", surface.StatusBusy)
	h := startRunningDaemon(t, agent)
	id := queueID(t, h.receipt(map[string]any{"action": "send", "sessionId": "target", "sourceSessionId": "sender", "message": "rejected later"}))
	agent.failSends("target", surface.DeliveryTerminal(errors.New("target rejected input"), surface.DeliveryInvalidRequest))
	agent.setStatus("target", surface.StatusIdle)
	testkit.Eventually(t, "the sender's ask", 5*time.Second, func() bool {
		asks := openDeliveryAsks(t, h.store)
		return len(asks) == 1 && asks[0].RoutedTo == "sender"
	})
	testkit.Eventually(t, "sender notice", 5*time.Second, func() bool { return len(agent.deliveredTo("sender")) > 0 })
	h.awaitQueueItem(id, "the dead letter", func(item dashboardQueue) bool {
		return item.Status == "dead" && item.Evidence == surface.EvidenceFailed
	})
	if notices := agent.deliveredTo("sender"); len(notices) != 1 {
		t.Fatalf("sender notices=%+v", notices)
	}
	if attempts := agent.attemptsFor("target"); attempts != 2 {
		t.Fatalf("attempts=%d", attempts)
	}
}

func TestUnavailableTargetKeepsQueuedMessageAndDeliversOnceAfterRecovery(t *testing.T) {
	agent := newScriptedAgent("target")
	agent.setStatus("target", surface.StatusBusy)
	h := startRunningDaemon(t, agent)
	const backoff = 200 * time.Millisecond
	h.store.SetRetryBackoff(backoff)
	id := queueID(t, h.receipt(map[string]any{"action": "send", "sessionId": "target", "message": "survive the outage"}))
	agent.failSends("target", surface.DeliveryUnavailable(errors.New("bridge restarting")))
	agent.setStatus("target", surface.StatusIdle)
	testkit.Eventually(t, "deferred attempt", 5*time.Second, func() bool { return agent.attemptsFor("target") >= 2 })
	h.awaitQueueItem(id, "the unavailable delivery kept pending with its failure recorded", func(item dashboardQueue) bool {
		return !item.Historical && item.Status == "pending" && item.Attempts == 0 && item.LastError != ""
	})
	agent.failSends("target", nil)
	// Nothing retries an unavailable target early: the message is tried again
	// once its backoff ends.
	testkit.Eventually(t, "recovered delivery", backoff+5*time.Second, func() bool { return len(agent.deliveredTo("target")) > 0 })
	settle()
	if got := agent.deliveredTo("target"); len(got) != 1 {
		t.Fatalf("delivered=%+v", got)
	}
	h.awaitQueueItem(id, "the delivery recorded", delivered)
}

func TestAMessageItsSenderCannotSendHoldsOnlyThatSendersLaterMessages(t *testing.T) {
	agent := newScriptedAgent("sim", "lead", "target")
	agent.setStatus("target", surface.StatusBusy)
	h := startRunningDaemon(t, agent)
	const backoff = 200 * time.Millisecond
	h.store.SetRetryBackoff(backoff)
	send := func(sender, message string) int64 {
		return queueID(t, h.receipt(map[string]any{"action": "send", "sessionId": "target", "sourceSessionId": sender, "message": message, "busyDelivery": "queue"}))
	}
	stuck, followUp := send("sim", "first from sim"), send("sim", "second from sim")
	fromLead := send("lead", "from the lead")
	agent.failSendsFrom("sim", surface.DeliveryUnavailable(errors.New("register Claude peer: sender is offline")))
	agent.setStatus("target", surface.StatusIdle)
	h.awaitQueueItem(fromLead, "the lead's message delivered past the held one", delivered)
	// The held message is retried on a backoff, so it is pending between
	// attempts and inflight during one; either way it keeps its deferral.
	if item := h.queueItem(stuck); item.Historical || (item.Status != "pending" && item.Status != "inflight") || item.LastError == "" {
		t.Fatalf("held message=%+v, want it still queued with its deferral", item)
	}
	for _, message := range agent.deliveredTo("target") {
		if message.text == "first from sim" {
			t.Fatal("the held message was delivered while its sender could not send")
		}
	}
	if item := h.queueItem(followUp); item.Historical {
		t.Fatalf("the held sender's later message went first: %+v", item)
	}
	agent.failSendsFrom("sim", nil)
	h.awaitQueueItem(followUp, "the held sender's messages delivered once it can send", delivered)
	var order []string
	for _, message := range agent.deliveredTo("target") {
		order = append(order, message.text)
	}
	if want := []string{"from the lead", "first from sim", "second from sim"}; !reflect.DeepEqual(order, want) {
		t.Fatalf("delivered=%q, want %q", order, want)
	}
}

func TestQueuedMessageWaitsThroughObservationOutageAndDeliversOnce(t *testing.T) {
	agent := newScriptedAgent("target")
	agent.setStatus("target", surface.StatusBusy)
	h := startRunningDaemon(t, agent)
	id := queueID(t, h.receipt(map[string]any{"action": "send", "sessionId": "target", "message": "deliver after bridge recovery"}))
	agent.failObservation("target", errors.New("Codex Desktop bridge was replaced; rebinding"))
	agent.setStatus("target", surface.StatusIdle)
	settle()
	if item := h.queueItem(id); item.Historical || item.Status != "pending" || item.Attempts != 0 || len(agent.deliveredTo("target")) != 0 {
		t.Fatalf("observation outage touched the queued message: item=%+v", item)
	}
	agent.failObservation("target", nil)
	testkit.Eventually(t, "delivery after recovery", 5*time.Second, func() bool { return h.queueItem(id).Historical })
	settle()
	if got := agent.deliveredTo("target"); len(got) != 1 {
		t.Fatalf("delivered=%+v", got)
	}
	if item := h.queueItem(id); item.Attempts != 1 || item.Evidence != surface.EvidenceDelivered {
		t.Fatalf("queue item=%+v", item)
	}
}

func TestQueuedMessageWaitsWhileTargetStatusIsUnknown(t *testing.T) {
	agent := newScriptedAgent("target")
	agent.setStatus("target", surface.StatusBusy)
	h := startRunningDaemon(t, agent)
	id := queueID(t, h.receipt(map[string]any{"action": "send", "sessionId": "target", "message": "hold until known"}))
	agent.setStatus("target", surface.StatusUnknown)
	settle()
	if got := agent.deliveredTo("target"); len(got) != 0 {
		t.Fatalf("delivered while status unknown: %+v", got)
	}
	agent.setStatus("target", surface.StatusIdle)
	testkit.Eventually(t, "delivery once idle", 5*time.Second, func() bool { return h.queueItem(id).Historical })
	if got := agent.deliveredTo("target"); len(got) != 1 {
		t.Fatalf("delivered=%+v", got)
	}
}

func TestSteerSendToBusySessionSteersActiveTurnOnce(t *testing.T) {
	agent := newScriptedAgent("target")
	agent.setStatus("target", surface.StatusBusy)
	h := startRunningDaemon(t, agent)
	receipt := h.receipt(map[string]any{"action": "send", "sessionId": "target", "busyDelivery": "steer", "message": "also check the docs"})
	if receipt["evidence"] != string(surface.EvidenceDelivered) {
		t.Fatalf("receipt=%v", receipt)
	}
	agent.setStatus("target", surface.StatusIdle)
	settle()
	got := agent.deliveredTo("target")
	if len(got) != 1 || !got[0].steered || got[0].text != surface.CLILabel+"also check the docs" {
		t.Fatalf("delivered=%+v", got)
	}
}

func TestRelayForwardsOnlyNewCompletionsOnce(t *testing.T) {
	agent := newScriptedAgent("worker", "reviewer")
	agent.complete("worker", "turn-old", "finished before the route existed")
	h := startRunningDaemon(t, agent)
	settle()
	h.action(map[string]any{"action": "relay-add", "fromId": "worker", "toId": "reviewer"})
	settle()
	if got := agent.deliveredTo("reviewer"); len(got) != 0 {
		t.Fatalf("baseline completion was relayed: %+v", got)
	}
	agent.complete("worker", "turn-new", "the fix is ready for review")
	testkit.Eventually(t, "relayed completion", 5*time.Second, func() bool { return len(agent.deliveredTo("reviewer")) > 0 })
	settle()
	got := agent.deliveredTo("reviewer")
	if len(got) != 1 || !strings.Contains(got[0].text, "the fix is ready for review") {
		t.Fatalf("relayed=%+v", got)
	}
}

func TestOneShotRelayFiresForTheFirstCompletionOnly(t *testing.T) {
	agent := newScriptedAgent("worker", "reviewer")
	h := startRunningDaemon(t, agent)
	settle()
	h.action(map[string]any{"action": "relay-add", "fromId": "worker", "toId": "reviewer", "once": true})
	settle()
	agent.complete("worker", "turn-1", "first result")
	testkit.Eventually(t, "first relay", 5*time.Second, func() bool { return len(agent.deliveredTo("reviewer")) > 0 })
	agent.complete("worker", "turn-2", "second result")
	settle()
	got := agent.deliveredTo("reviewer")
	if len(got) != 1 || !strings.Contains(got[0].text, "first result") {
		t.Fatalf("relayed=%+v", got)
	}
	testkit.Eventually(t, "spent one-shot relay", 5*time.Second, func() bool {
		relays := h.relays()
		return len(relays) == 1 && !relays[0].Active && relays[0].FireCount == 1
	})
}

func TestRelayToBusyTargetQueuesOnceThenDeliversOnce(t *testing.T) {
	agent := newScriptedAgent("worker", "reviewer")
	agent.setStatus("reviewer", surface.StatusBusy)
	h := startRunningDaemon(t, agent)
	settle()
	h.action(map[string]any{"action": "relay-add", "fromId": "worker", "toId": "reviewer"})
	settle()
	agent.complete("worker", "turn-new", "review this while you are busy")
	testkit.Eventually(t, "queued relay", 5*time.Second, func() bool { return len(h.queue()) > 0 })
	settle()
	queued := h.queue()
	if len(queued) != 1 || queued[0].SessionID != "reviewer" || queued[0].Historical || len(agent.deliveredTo("reviewer")) != 0 {
		t.Fatalf("busy relay target: queue=%+v delivered=%+v", queued, agent.deliveredTo("reviewer"))
	}
	agent.setStatus("reviewer", surface.StatusIdle)
	testkit.Eventually(t, "delivered relay", 5*time.Second, func() bool { return h.queueItem(queued[0].ID).Historical })
	settle()
	if got := agent.deliveredTo("reviewer"); len(got) != 1 || !strings.Contains(got[0].text, "review this while you are busy") {
		t.Fatalf("relayed=%+v", got)
	}
	history, err := h.store.ListHistory(50, "reviewer")
	if err != nil {
		t.Fatal(err)
	}
	rows := 0
	for _, entry := range history {
		if entry.QueueID != queued[0].ID {
			continue
		}
		if rows++; entry.SourceSessionID != "worker" {
			t.Fatalf("history=%+v, want every row of the relayed message from its sender", history)
		}
	}
	if rows < 2 {
		t.Fatalf("history=%+v, want the queued and the delivered row", history)
	}
}

func TestSendToASessionWithNoReplyRouteIsRefusedWithItsReason(t *testing.T) {
	h := startRunningDaemon(t, newScriptedAgent("target"))
	unrepliable, err := h.store.EnsureUnrepliableSender("h0123456789ab", "worker-1", "vps/builder")
	if err != nil {
		t.Fatal(err)
	}
	for target, reason := range map[string]string{
		surface.PersonSessionID: "Put your answer in your reply",
		surface.CLISessionID:    "Agenthail CLI",
		unrepliable:             "agenthail send h0123456789ab::worker-1",
	} {
		status, body := h.request(http.MethodPost, "/api/v1/actions", map[string]any{"action": "send", "sessionId": target, "message": "please rerun the build"})
		var decoded struct {
			Error struct {
				Message string `json:"message"`
			} `json:"error"`
		}
		if err := json.Unmarshal(body, &decoded); err != nil {
			t.Fatalf("send %s body=%s: %v", target, body, err)
		}
		if status != http.StatusConflict || !strings.Contains(decoded.Error.Message, "not delivered") || !strings.Contains(decoded.Error.Message, reason) {
			t.Fatalf("send %s status=%d body=%s", target, status, body)
		}
	}
	if count := h.store.QueueCount(surface.PersonSessionID) + h.store.QueueCount(surface.CLISessionID) + h.store.QueueCount(unrepliable); count != 0 {
		t.Fatalf("queued %d messages for sessions nothing reads", count)
	}
}

func TestAnActionReachesTheSessionNamedInAPeerMessagesFromSession(t *testing.T) {
	agent := newScriptedAgent("target")
	h := startRunningDaemon(t, agent)
	settle()
	h.action(map[string]any{"action": "send", "sessionId": surface.PeerUUID(surface.KindCodex, "target"), "message": "replying to your message"})
	testkit.Eventually(t, "the reply delivered", 5*time.Second, func() bool { return len(agent.deliveredTo("target")) == 1 })
}
