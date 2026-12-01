package voice

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"reflect"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/delivery"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/surfacetest"
	"github.com/zm2231/agenthail/internal/testkit"
)

type fixtureProvider struct {
	mu           sync.Mutex
	creates      int
	instructions string
	requests     []string
	params       []map[string]any
	err          error
	failMethod   map[string]error
	createErr    error
	pending      []Batch
	consumed     time.Time
	interrupts   int
	speaking     chan struct{}
	speakingText string
	unspoken     int
	respondErr   error
	releases     []string
	gate         *gate
	// ticks releases one Poll each, as its wait running out would; arrived
	// releases one as Codex sending an event would.
	ticks   <-chan time.Time
	arrived chan struct{}
	// waiting counts observers waiting on ticks, in Poll or on the
	// service's clock.
	waiting  atomic.Int32
	lastWait time.Duration
	// lost makes every Poll report its events lost, as a dropped source does.
	lost      bool
	polls     int
	toolCalls []struct {
		requestID string
		success   bool
		text      string
	}
}

type targetFixture struct {
	mu   sync.Mutex
	gate *gate
	// perTurn gives each send its own turn, whose reply the test supplies.
	perTurn         bool
	quiet           bool
	movesTo         string
	alias           string
	turns           int
	replies         map[string]chan string
	session         surface.Session
	sent            []string
	stream          func(func(surface.StreamEvent))
	turnID          string
	observation     *surface.TurnObservation
	interrupts      int
	interruptTurnID string
	activeTurnID    string
	capabilities    surface.Capabilities
	watchDone       chan struct{}
	streaming       chan struct{}
	journal         *targetJournal
}

func (f *targetFixture) Name() surface.SurfaceKind { return f.session.Surface }

// Route mirrors the Claude adapter: a session with a native socket takes it.
func (f *targetFixture) Route(session *surface.Session, _ surface.Author) surface.Route {
	if session.Transport == "uds" {
		return surface.RoutePeer
	}
	return surface.RouteSend
}

func (f *targetFixture) RuntimeKinds() []surface.RuntimeKind {
	return surfacetest.RuntimeKinds(f.Name())
}
func (f *targetFixture) List(context.Context) ([]surface.Session, error) {
	return []surface.Session{f.session}, nil
}
func (f *targetFixture) Resolve(ctx context.Context, id string) (*surface.Session, error) {
	if err := f.gate.wait(ctx, "Resolve"); err != nil {
		return nil, err
	}
	if id != f.session.ID {
		return nil, errors.New("unknown target")
	}
	copy := f.session
	return &copy, nil
}
func (f *targetFixture) Observe(ctx context.Context, _ *surface.Session) (*surface.TurnObservation, error) {
	if err := f.gate.wait(ctx, "Observe"); err != nil {
		return nil, err
	}
	if f.observation != nil {
		return f.observation, nil
	}
	return &surface.TurnObservation{Status: surface.StatusIdle}, nil
}
func (f *targetFixture) Send(ctx context.Context, session *surface.Session, message string) (*surface.SendResult, error) {
	if err := f.gate.wait(ctx, "Send"); err != nil {
		return nil, err
	}
	f.mu.Lock()
	f.sent = append(f.sent, message)
	f.mu.Unlock()
	_ = f.gate.wait(context.WithoutCancel(ctx), "Sent")
	f.mu.Lock()
	if f.movesTo != "" {
		session.ID = f.movesTo
	}
	if f.quiet {
		uuid := f.turnID
		if f.perTurn {
			f.turns++
			uuid = fmt.Sprintf("frame-%d", f.turns)
		}
		f.mu.Unlock()
		return &surface.SendResult{UUID: uuid, Accepted: true}, nil
	}
	if f.perTurn {
		f.turns++
		turnID := fmt.Sprintf("turn-%d", f.turns)
		if f.replies == nil {
			f.replies = map[string]chan string{}
		}
		f.replies[turnID] = make(chan string, 1)
		f.mu.Unlock()
		f.journalReply(turnID, message)
		return &surface.SendResult{UUID: turnID, Accepted: true}, nil
	}
	f.mu.Unlock()
	turnID := f.turnID
	if turnID == "" {
		turnID = "target-turn"
	}
	f.journalReply(turnID, message)
	return &surface.SendResult{UUID: turnID, Accepted: true}, nil
}

func (f *targetFixture) journalReply(turnID, prompt string) {
	if f.journal != nil {
		go f.journal.replay(f.session, turnID, prompt)
	}
}

// reply finishes a per-turn send's turn with text.
func (f *targetFixture) reply(turnID, text string) {
	f.mu.Lock()
	reply := f.replies[turnID]
	f.mu.Unlock()
	reply <- text
}

func (f *targetFixture) sends() []string {
	f.mu.Lock()
	defer f.mu.Unlock()
	return append([]string(nil), f.sent...)
}
func (f *targetFixture) Reply(context.Context, *surface.Session, int) (*surface.ReplyResult, error) {
	return &surface.ReplyResult{}, nil
}
func (f *targetFixture) Tail(context.Context, *surface.Session, int) ([]surface.Exchange, error) {
	return nil, nil
}
func (f *targetFixture) Stream(ctx context.Context, _ *surface.Session, turnID string, callback func(surface.StreamEvent), _ time.Duration) error {
	if f.watchDone != nil {
		go func() { <-ctx.Done(); close(f.watchDone) }()
	}
	if f.perTurn {
		f.mu.Lock()
		reply := f.replies[turnID]
		f.mu.Unlock()
		if reply == nil {
			return errors.New("wrong turn")
		}
		select {
		case text := <-reply:
			callback(surface.StreamEvent{ID: "reply-" + turnID, Operation: "upsert", Final: true, Kind: "text", Text: text})
			return nil
		case <-ctx.Done():
			return ctx.Err()
		}
	}
	if turnID != "target-turn" {
		return errors.New("wrong turn")
	}
	if f.streaming != nil {
		close(f.streaming)
		<-ctx.Done()
		return ctx.Err()
	}
	if f.stream != nil {
		f.stream(callback)
	}
	return nil
}
func (f *targetFixture) GoalSet(context.Context, *surface.Session, string) error {
	return surface.ErrUnsupported
}
func (f *targetFixture) GoalClear(context.Context, *surface.Session) error {
	return surface.ErrUnsupported
}
func (f *targetFixture) GoalGet(context.Context, *surface.Session) (*surface.GoalState, error) {
	return nil, surface.ErrUnsupported
}
func (f *targetFixture) Compact(context.Context, *surface.Session) error {
	return surface.ErrUnsupported
}
func (f *targetFixture) Model(context.Context, *surface.Session, string) (string, error) {
	return "", surface.ErrUnsupported
}
func (f *targetFixture) Interrupt(context.Context, *surface.Session) error {
	f.interrupts++
	return nil
}
func (f *targetFixture) InterruptTurn(_ context.Context, _ *surface.Session, turnID string) error {
	if f.activeTurnID != "" && f.activeTurnID != turnID {
		return errors.New("selected turn changed before interruption")
	}
	f.interrupts++
	f.interruptTurnID = turnID
	return nil
}
func (f *targetFixture) Steer(context.Context, *surface.Session, string) error {
	return surface.ErrUnsupported
}
func (f *targetFixture) Capabilities() surface.Capabilities {
	if f.capabilities.Interrupt {
		return f.capabilities
	}
	return surface.Capabilities{Send: true, Stream: true}
}

func (p *fixtureProvider) Create(ctx context.Context, cwd, instructions string) (*surface.Session, error) {
	if err := p.gate.wait(ctx, "Create"); err != nil {
		return nil, err
	}
	p.mu.Lock()
	defer p.mu.Unlock()
	p.creates++
	p.instructions = instructions
	id := "operator"
	if p.creates > 1 {
		id = fmt.Sprintf("operator-%d", p.creates)
	}
	return &surface.Session{ID: id, Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Name: "Voice operator", Cwd: cwd, Transport: "desktop"}, p.createErr
}
func (p *fixtureProvider) Cursor(ctx context.Context, _ *surface.Session) (Cursor, error) {
	if err := p.gate.wait(ctx, "Cursor"); err != nil {
		return Cursor{}, err
	}
	return Cursor{Source: "fixture", Position: 10}, nil
}
func (p *fixtureProvider) Poll(ctx context.Context, after Cursor, _ string, wait time.Duration) (Batch, error) {
	p.mu.Lock()
	arrived := p.arrived
	p.lastWait = wait
	p.polls++
	lost := p.lost
	p.mu.Unlock()
	if lost {
		return Batch{Cursor: after, Lost: true}, nil
	}
	if wait > 0 {
		p.waiting.Add(1)
		defer p.waiting.Add(-1)
		select {
		case <-arrived:
		case at, open := <-p.ticks:
			if !open {
				return Batch{Cursor: after}, errors.New("fixture closed")
			}
			p.mu.Lock()
			p.consumed = at
			p.mu.Unlock()
		case <-ctx.Done():
			return Batch{Cursor: after}, ctx.Err()
		}
	}
	if err := p.gate.wait(ctx, "Poll"); err != nil {
		return Batch{}, err
	}
	p.mu.Lock()
	defer p.mu.Unlock()
	b := Batch{Cursor: after}
	if len(p.pending) > 0 {
		b, p.pending = p.pending[0], p.pending[1:]
	}
	return b, nil
}

func (p *fixtureProvider) cycleTick() time.Time {
	p.mu.Lock()
	defer p.mu.Unlock()
	at := p.consumed
	p.consumed = time.Time{}
	return at
}

func (p *fixtureProvider) RespondDynamicToolCall(_ context.Context, requestID, _ string, success bool, text string) error {
	p.mu.Lock()
	defer p.mu.Unlock()
	p.toolCalls = append(p.toolCalls, struct {
		requestID string
		success   bool
		text      string
	}{requestID, success, text})
	return p.respondErr
}
func (p *fixtureProvider) Request(ctx context.Context, _ *surface.Session, method string, params map[string]any) error {
	if err := p.gate.wait(ctx, method); err != nil {
		return err
	}
	p.mu.Lock()
	speaking, speakingText := p.speaking, p.speakingText
	p.mu.Unlock()
	if speaking != nil && method == "thread/realtime/appendText" && params["text"] == speakingText {
		close(speaking)
		<-ctx.Done()
		p.mu.Lock()
		p.unspoken++
		p.mu.Unlock()
		return ctx.Err()
	}
	p.mu.Lock()
	defer p.mu.Unlock()
	if err := p.failMethod[method]; err != nil {
		return err
	}
	p.requests = append(p.requests, method)
	p.params = append(p.params, params)
	return p.err
}
func (p *fixtureProvider) Interrupt(ctx context.Context, _ *surface.Session) error {
	if err := p.gate.wait(ctx, "Interrupt"); err != nil {
		return err
	}
	p.mu.Lock()
	defer p.mu.Unlock()
	p.interrupts++
	return nil
}

func (p *fixtureProvider) Release(threadID string, _ Cursor) {
	_ = p.gate.wait(context.Background(), "Release")
	p.mu.Lock()
	defer p.mu.Unlock()
	p.releases = append(p.releases, threadID)
}

func (p *fixtureProvider) released() []string {
	p.mu.Lock()
	defer p.mu.Unlock()
	return append([]string(nil), p.releases...)
}

func (p *fixtureProvider) failRequests(err error) {
	p.mu.Lock()
	defer p.mu.Unlock()
	p.err = err
}

func (p *fixtureProvider) failCreate(err error) {
	p.mu.Lock()
	defer p.mu.Unlock()
	p.createErr = err
}

func (p *fixtureProvider) snapshot() (requests []string, interrupts, creates int) {
	p.mu.Lock()
	defer p.mu.Unlock()
	return append([]string(nil), p.requests...), p.interrupts, p.creates
}

func (p *fixtureProvider) spoken() []string {
	p.mu.Lock()
	defer p.mu.Unlock()
	var texts []string
	for _, params := range p.params {
		if text, ok := params["text"].(string); ok {
			texts = append(texts, text)
		}
	}
	return texts
}

type fixtureOptions struct {
	register       func(context.Context, surface.Session) error
	target         *targetFixture
	operatorSource func(*surface.Session, bool)
	stream         SessionStreamProvider
	path           string
}

type voiceFixture struct {
	t        *testing.T
	service  *Service
	provider *fixtureProvider
	path     string
	ticks    chan time.Time
	// clockTicks feeds the service's tickers apart from Poll, as real tickers
	// are, so a follower waiting on a delegation cannot take the poll's tick.
	clockTicks chan time.Time
	mu         sync.Mutex
	now        time.Time
	cycles     chan time.Time
	ticked     int64
	gate       *gate
	target     *targetFixture
}

// gate holds a fixture call by name until the test releases it or the
// call's context ends.
type gate struct {
	mu      sync.Mutex
	held    map[string]chan struct{}
	entered chan string
	waiting int
}

func (g *gate) waiters() int {
	g.mu.Lock()
	defer g.mu.Unlock()
	return g.waiting
}

func (g *gate) hold(name string) {
	g.mu.Lock()
	defer g.mu.Unlock()
	if g.held == nil {
		g.held = map[string]chan struct{}{}
	}
	g.held[name] = make(chan struct{})
}

func (g *gate) release(name string) {
	g.mu.Lock()
	defer g.mu.Unlock()
	if held := g.held[name]; held != nil {
		close(held)
		delete(g.held, name)
	}
}

func (g *gate) wait(ctx context.Context, name string) error {
	if g == nil {
		return nil
	}
	g.mu.Lock()
	held := g.held[name]
	g.mu.Unlock()
	if held == nil {
		return nil
	}
	g.mu.Lock()
	g.waiting++
	g.mu.Unlock()
	defer func() {
		g.mu.Lock()
		g.waiting--
		g.mu.Unlock()
	}()
	g.entered <- name
	select {
	case <-held:
		return nil
	case <-ctx.Done():
		return ctx.Err()
	}
}

// reached waits until a held call named name is waiting.
func (g *gate) reached(t *testing.T, name string) {
	t.Helper()
	deadline := time.After(5 * time.Second)
	for {
		select {
		case got := <-g.entered:
			if got == name {
				return
			}
		case <-deadline:
			t.Fatalf("%s was never called", name)
		}
	}
}

func fixture(t *testing.T) (*voiceFixture, *fixtureProvider) {
	f := newFixture(t, fixtureOptions{})
	return f, f.provider
}

func newFixture(t *testing.T, options fixtureOptions) *voiceFixture {
	t.Helper()
	g := &gate{entered: make(chan string, 16)}
	f := &voiceFixture{t: t, gate: g, provider: &fixtureProvider{gate: g}, path: filepath.Join(t.TempDir(), "voice", "operator.json"), ticks: make(chan time.Time), clockTicks: make(chan time.Time), now: time.Unix(1_700_000_000, 0)}
	f.provider.ticks = f.ticks
	var resolver TargetResolver
	if options.path != "" {
		f.path = options.path
	}
	if target := options.target; target != nil {
		target.gate = g
		if options.stream == nil {
			target.journal = &targetJournal{target: target}
			options.stream = target.journal
		}
		resolver = func(ctx context.Context, id string) (*Target, error) {
			resolved, err := target.Resolve(ctx, id)
			if err != nil {
				return nil, err
			}
			return &Target{Session: resolved, Adapter: target, Alias: target.alias}, nil
		}
	}
	manual := clock{
		now: func() time.Time {
			f.mu.Lock()
			defer f.mu.Unlock()
			return f.now
		},
		ticker: func() (<-chan time.Time, func()) {
			f.provider.waiting.Add(1)
			return f.clockTicks, func() { f.provider.waiting.Add(-1) }
		},
	}
	f.service = newService(f.path, f.provider, options.register, resolver, delivery.Dispatcher{}, options.operatorSource, options.stream, manual)
	f.cycles = make(chan time.Time, 16)
	f.service.cycled = func() {
		if at := f.provider.cycleTick(); !at.IsZero() {
			select {
			case f.cycles <- at:
			default:
			}
		}
	}
	t.Cleanup(func() {
		close(f.ticks)
		close(f.clockTicks)
	})
	t.Cleanup(f.service.Close)
	return f
}

func (f *voiceFixture) Apply(a Action) (State, error) {
	return f.service.Apply(context.Background(), "phone", a)
}

func (f *voiceFixture) View() State { return f.service.View("phone") }

func (f *voiceFixture) advance(d time.Duration) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.now = f.now.Add(d)
}

// A poll woken to recompute its wait finishes a cycle too, so tick waits for its own.
func (f *voiceFixture) tick() {
	f.t.Helper()
	f.ticked++
	at := time.Unix(0, f.ticked)
	select {
	case f.ticks <- at:
	case <-time.After(time.Second):
		f.t.Fatal("call observer is not running")
	}
	deadline := time.After(5 * time.Second)
	for {
		select {
		case done := <-f.cycles:
			if done.Equal(at) {
				f.parked()
				return
			}
		case <-deadline:
			f.t.Fatal("call observer did not finish the cycle of its tick")
		}
	}
}

// parked waits until the observer has computed its next poll's wait and is
// waiting on a tick, or has stopped. A clock advance before then would be
// read by that wait, and a poll whose deadline has already passed does not
// wait for a tick at all.
func (f *voiceFixture) parked() {
	f.t.Helper()
	testkit.Eventually(f.t, "the call observer to wait for its next tick or stop", 5*time.Second, func() bool {
		f.service.mu.Lock()
		running := f.service.running
		f.service.mu.Unlock()
		return !running || f.provider.waiting.Load() > 0
	})
}

func (f *voiceFixture) observe(events ...Event) {
	f.t.Helper()
	f.provider.mu.Lock()
	f.provider.pending = append(f.provider.pending, Batch{Cursor: Cursor{Source: "fixture", Position: 20}, Events: events})
	f.provider.mu.Unlock()
	f.tick()
}

func (f *voiceFixture) loseEvents(events ...Event) {
	f.t.Helper()
	f.provider.mu.Lock()
	f.provider.pending = append(f.provider.pending, Batch{Lost: true, Cursor: Cursor{Source: "replacement", Position: 2}, Events: events})
	f.provider.mu.Unlock()
	f.tick()
}

func apply(t *testing.T, f *voiceFixture, a Action) State {
	t.Helper()
	v, err := f.Apply(a)
	if err != nil {
		t.Fatal(err)
	}
	return v
}

func startFixture(t *testing.T, f *voiceFixture) {
	apply(t, f, Action{Action: "prepare"})
	apply(t, f, Action{Action: "start", AttemptID: "call-a", SDP: "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\n"})
}

func connectFixture(t *testing.T, f *voiceFixture) {
	startFixture(t, f)
	f.observe(Event{Method: "thread/realtime/started", Params: map[string]any{"realtimeSessionId": "call-a"}}, Event{Method: "thread/realtime/sdp", Params: map[string]any{"sdp": "v=0 answer"}})
	apply(t, f, Action{Action: "connected", AttemptID: "call-a"})
}

func hangUp(t *testing.T, f *voiceFixture) {
	apply(t, f, Action{Action: "stop", AttemptID: "call-a"})
	f.observe(Event{Method: "thread/realtime/closed", Params: map[string]any{}})
}

func targetSelected(t *testing.T, target *targetFixture) *voiceFixture {
	f := newFixture(t, fixtureOptions{target: target})
	apply(t, f, Action{Action: "prepare"})
	apply(t, f, Action{Action: "select", TargetID: target.session.ID})
	connectFixture(t, f)
	return f
}

func delegation(sequence int64) Event {
	return Event{Sequence: sequence, Method: "thread/realtime/itemAdded", Params: map[string]any{"item": map[string]any{"type": "handoff_request", "handoff_id": fmt.Sprint("handoff-", sequence), "input_transcript": "deliver"}}}
}

// events is every event the current call logged. It never takes s.mu, which
// a test may hold, and waits briefly for the file to reach the published
// logSeq, since log writes run after s.mu is released.
func (f *voiceFixture) events() []Event {
	f.t.Helper()
	s := f.service
	deadline := time.Now().Add(2 * time.Second)
	for {
		published := s.published.Load().state
		attemptID, want := published.AttemptID, published.LogSeq
		var events []Event
		var last int64
		for after := int64(0); ; {
			page, err := s.Log(attemptID, after, 0)
			if err != nil && time.Now().Before(deadline) {
				break
			}
			if err != nil {
				f.t.Fatalf("read the call log: %v", err)
			}
			for _, entry := range page.Entries {
				events = append(events, entry.Event)
				after, last = entry.Seq, entry.Seq
			}
			if len(page.Entries) == 0 {
				break
			}
		}
		if last >= want || time.Now().After(deadline) {
			return events
		}
		time.Sleep(5 * time.Millisecond)
	}
}

func hasEventWith(events []Event, method, key, value string) bool {
	for _, event := range events {
		if event.Method == method && event.Params[key] == value {
			return true
		}
	}
	return false
}

func hasEvent(events []Event, method string) bool {
	for _, event := range events {
		if event.Method == method {
			return true
		}
	}
	return false
}

func TestPersistentOperatorLoadsLiteralSkillWithoutStartingTurn(t *testing.T) {
	f, p := fixture(t)
	first := apply(t, f, Action{Action: "prepare"})
	second := apply(t, f, Action{Action: "prepare"})
	requests, _, creates := p.snapshot()
	if first.Session.ID != second.Session.ID || creates != 1 || len(requests) != 0 {
		t.Fatalf("duplicate operator or startup turn: creates=%d requests=%v", creates, requests)
	}
	if p.instructions != Instructions || first.SkillDigest == "" {
		t.Fatal("operator did not receive its instructions")
	}
	reopened := New(f.path, p, nil)
	t.Cleanup(reopened.Close)
	if v, err := reopened.Apply(context.Background(), "phone", Action{Action: "prepare"}); err != nil || v.Session.ID != "operator" || p.creates != 1 {
		t.Fatalf("resume v=%+v err=%v creates=%d", v, err, p.creates)
	}
	info, err := os.Stat(f.path)
	if err != nil || info.Mode().Perm() != 0600 {
		t.Fatalf("private state: %v %v", info, err)
	}
}

func TestNewOperatorCreatesDistinctPersistentThreadAndRetainsOldThread(t *testing.T) {
	var registered []string
	f := newFixture(t, fixtureOptions{register: func(_ context.Context, session surface.Session) error {
		registered = append(registered, session.ID)
		return nil
	}})
	connectFixture(t, f)
	hangUp(t, f)
	first := f.View()
	if len(f.events()) == 0 {
		t.Fatal("call left no conversation events to clear")
	}
	second := apply(t, f, Action{Action: "new"})
	if first.Session.ID == second.Session.ID || second.Session.ID != "operator-2" || f.provider.creates != 2 {
		t.Fatalf("new operator was not distinct: first=%+v second=%+v creates=%d", first.Session, second.Session, f.provider.creates)
	}
	if calls, err := f.service.Calls(); err != nil || len(calls) != 0 || second.Phase != "ready" || second.LogSeq != 0 {
		t.Fatalf("new operator inherited prior conversation state: %+v", second)
	}
	if !reflect.DeepEqual(registered, []string{"operator", "operator-2"}) {
		t.Fatalf("old and new operators were not both registered: %v", registered)
	}
	reopened := New(f.path, f.provider, nil)
	t.Cleanup(reopened.Close)
	if got := reopened.View("phone"); got.Session == nil || got.Session.ID != "operator-2" || got.LogSeq != 0 {
		t.Fatalf("new operator identity was not durable: %+v", got)
	}
}

func TestNewOperatorFailsClosedAcrossActiveAndUnknownCreation(t *testing.T) {
	f, p := fixture(t)
	connectFixture(t, f)
	first := f.View()
	if _, err := f.Apply(Action{Action: "new"}); err == nil || p.creates != 1 {
		t.Fatal("active call allowed operator replacement")
	}
	hangUp(t, f)
	p.failCreate(surface.DeliveryOutcomeUnknown(errors.New("lost replacement reply")))
	if got, err := f.Apply(Action{Action: "new"}); err == nil || got.Session.ID != first.Session.ID || got.Phase != "creating" {
		t.Fatalf("unknown replacement discarded the inspectable prior thread: got=%+v err=%v", got, err)
	}
	if _, err := f.Apply(Action{Action: "new"}); err == nil || p.creates != 2 {
		t.Fatal("unknown replacement was retried")
	}
}

func TestCallLifecycleIsAudioSeparateFromWork(t *testing.T) {
	f, p := fixture(t)
	startFixture(t, f)
	if v := f.View(); v.Phase != "starting" || v.SDP != "" {
		t.Fatalf("accepted RPC is not connected: %+v", v)
	}
	f.observe(Event{Method: "thread/realtime/started", Params: map[string]any{"realtimeSessionId": "call-a"}})
	if f.View().Phase != "starting" {
		t.Fatal("started event is not an SDP answer")
	}
	f.observe(Event{Method: "thread/realtime/sdp", Params: map[string]any{"sdp": "v=0 answer"}})
	if v := f.View(); v.Phase != "negotiating" || v.SDP != "v=0 answer" {
		t.Fatalf("answer was not exposed: %+v", v)
	}
	apply(t, f, Action{Action: "connected", AttemptID: "call-a"})
	apply(t, f, Action{Action: "stop", AttemptID: "call-a"})
	if _, interrupts, _ := p.snapshot(); f.View().Phase != "stopping" || interrupts != 0 {
		t.Fatal("hangup must await closure and not interrupt agent work")
	}
	f.observe(Event{Method: "thread/realtime/closed", Params: map[string]any{}})
	apply(t, f, Action{Action: "start", AttemptID: "call-b", SDP: "v=0 offer-b"})
	if requests, _, creates := p.snapshot(); creates != 1 || !reflect.DeepEqual(requests, []string{"thread/realtime/start", "thread/realtime/stop", "thread/realtime/start"}) {
		t.Fatalf("flow: %+v", requests)
	}
	apply(t, f, Action{Action: "interrupt"})
	if _, interrupts, _ := p.snapshot(); interrupts != 1 {
		t.Fatal("explicit interrupt did not use the native operation")
	}
}

func TestUnknownStartupIsNotReplayed(t *testing.T) {
	f, p := fixture(t)
	apply(t, f, Action{Action: "prepare"})
	p.failRequests(errors.New("response lost"))
	a := Action{Action: "start", AttemptID: "call-a", SDP: "v=0 offer"}
	if v, err := f.Apply(a); err == nil || v.Phase != "unknown" {
		t.Fatalf("v=%+v err=%v", v, err)
	}
	apply(t, f, a)
	if requests, _, _ := p.snapshot(); len(requests) != 1 {
		t.Fatal("unknown startup was replayed")
	}
	if _, err := f.Apply(Action{Action: "start", AttemptID: "call-b", SDP: "v=0 new"}); err == nil {
		t.Fatal("replaced an unconfirmed call")
	}
	f.observe(Event{Method: "thread/realtime/started", Params: map[string]any{"realtimeSessionId": "call-a"}}, Event{Method: "thread/realtime/sdp", Params: map[string]any{"sdp": "v=0 delayed answer"}})
	if f.View().Phase != "negotiating" {
		t.Fatal("late acceptance did not reconcile")
	}
	reopened := New(f.path, p, nil)
	t.Cleanup(reopened.Close)
	if reopened.View("phone").Phase != "unknown" || reopened.View("phone").SDP != "" {
		t.Fatal("restart pretended to retain a physical audio connection")
	}
}

func TestDeviceLeaseRejectsTakeoverAndHidesSDP(t *testing.T) {
	f, _ := fixture(t)
	startFixture(t, f)
	f.observe(Event{Method: "thread/realtime/started", Params: map[string]any{"realtimeSessionId": "call-a"}}, Event{Method: "thread/realtime/sdp", Params: map[string]any{"sdp": "v=0 private"}})
	if v := f.service.View("other-phone"); !v.Occupied || v.SDP != "" {
		t.Fatalf("leaked call: %+v", v)
	}
	for _, action := range []string{"prepare", "start", "connected", "text", "stop", "interrupt"} {
		if _, err := f.service.Apply(context.Background(), "other-phone", Action{Action: action, AttemptID: "call-a"}); err == nil {
			t.Fatalf("%s takeover accepted", action)
		}
	}
}

func TestOperatorSourceLifecycleTracksOnlyActiveTransitions(t *testing.T) {
	var mu sync.Mutex
	var calls []string
	f := newFixture(t, fixtureOptions{operatorSource: func(session *surface.Session, active bool) {
		mu.Lock()
		defer mu.Unlock()
		calls = append(calls, session.ID+":"+strconv.FormatBool(active))
	}})
	connectFixture(t, f)
	hangUp(t, f)
	f.service.Close()
	mu.Lock()
	defer mu.Unlock()
	if !reflect.DeepEqual(calls, []string{"operator:true", "operator:false"}) {
		t.Fatalf("operator source calls=%v", calls)
	}
}

func TestTextUnknownReceiptPreventsDuplicate(t *testing.T) {
	f, p := fixture(t)
	connectFixture(t, f)
	p.failRequests(errors.New("response lost"))
	a := Action{Action: "text", AttemptID: "call-a", MessageID: "message-a", Text: "Please inspect my agents"}
	v, err := f.Apply(a)
	if err == nil || v.TextReceipt != "unknown:message-a" {
		t.Fatalf("v=%+v err=%v", v, err)
	}
	if _, err = f.Apply(a); err == nil {
		t.Fatal("duplicate text accepted")
	}
	if requests, _, _ := p.snapshot(); len(requests) != 2 {
		t.Fatalf("unknown text was replayed: %v", requests)
	}
}

func TestDelegationUsesSelectedTargetAndOnlySpeaksCorrelatedTurn(t *testing.T) {
	target := &targetFixture{session: surface.Session{ID: "target-a", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Name: "Disposable Claude", Transport: "browser"}}
	spoken := make(chan struct{})
	target.stream = func(callback func(surface.StreamEvent)) {
		callback(surface.StreamEvent{Kind: "text", Text: "The correlated answer."})
		callback(surface.StreamEvent{ID: "partial-upsert", Operation: "upsert", Kind: "text", Text: "The partial answer."})
		callback(surface.StreamEvent{ID: "final-item", Operation: "upsert", Final: true, Kind: "text", Text: "The authoritative answer."})
		callback(surface.StreamEvent{ID: "final-item", Operation: "upsert", Final: true, Kind: "text", Text: "The authoritative answer."})
		close(spoken)
	}
	f := targetSelected(t, target)
	apply(t, f, Action{Action: "text", AttemptID: "call-a", MessageID: "voice-request-a", Text: "Inspect the current failure"})
	select {
	case <-spoken:
	case <-time.After(time.Second):
		t.Fatal("correlated target stream did not reach the audio handoff")
	}
	if !reflect.DeepEqual(target.sent, []string{"Inspect the current failure"}) {
		t.Fatalf("wrong target dispatch: %v", target.sent)
	}
	want := []string{"The correlated answer.", "The partial answer.", "The authoritative answer."}
	testkit.Eventually(t, "the correlated reply to be spoken", 5*time.Second, func() bool { return len(f.provider.spoken()) >= len(want) })
	if got := f.provider.spoken(); !reflect.DeepEqual(got, want) {
		t.Fatalf("spoken=%q want=%q", got, want)
	}
	v := f.View()
	if v.Target == nil || v.Target.ID != "target-a" || v.CodingProvider != "claude" || v.AudioProvider != "openai-realtime-via-codex" {
		t.Fatalf("capability contract missing from state: %+v", v)
	}
}

func TestDelegationEmptyButCompletedTurnIsNotFailure(t *testing.T) {
	target := &targetFixture{session: surface.Session{ID: "target-a", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Name: "Disposable Claude", Transport: "browser"}, watchDone: make(chan struct{})}
	target.stream = func(callback func(surface.StreamEvent)) {
		callback(surface.StreamEvent{ID: "codex:target-turn:done", Operation: "phase", TurnID: "target-turn", Kind: "done"})
	}
	f := targetSelected(t, target)
	apply(t, f, Action{Action: "text", AttemptID: "call-a", MessageID: "voice-request-a", Text: "Run the tool only"})
	select {
	case <-target.watchDone:
	case <-time.After(time.Second):
		t.Fatal("tool-only delegation did not finish")
	}
	if hasEvent(f.events(), "voice/delegation/failed") {
		t.Fatalf("completed tool-only turn surfaced a delegation failure: %+v", f.events())
	}
	if spoken := f.provider.spoken(); len(spoken) != 0 {
		t.Fatalf("empty turn handed text to realtime audio: %q", spoken)
	}
}

func TestDirectDelegationNormalizesClaudeMessagesPerItem(t *testing.T) {
	target := &targetFixture{session: surface.Session{ID: "target-a", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Name: "Claude", Transport: "browser"}}
	target.stream = func(callback func(surface.StreamEvent)) {
		callback(surface.StreamEvent{ID: "user", Role: "user", Kind: "message", Text: "do not speak"})
		callback(surface.StreamEvent{ID: "call", Role: "assistant", Kind: "toolCall", Text: "Read x"})
		callback(surface.StreamEvent{ID: "answer", Role: "assistant", Operation: "upsert", Version: 4, Kind: "text", Text: "part"})
		callback(surface.StreamEvent{ID: "answer", Role: "assistant", Operation: "upsert", Version: 13, Final: true, Kind: "message", Text: "part complete"})
		callback(surface.StreamEvent{ID: "second", Role: "assistant", Final: true, Kind: "message", Text: "second answer"})
		callback(surface.StreamEvent{Kind: "done"})
	}
	f := targetSelected(t, target)
	apply(t, f, Action{Action: "text", AttemptID: "call-a", MessageID: "voice-request-a", Text: "Run the task"})
	testkit.Eventually(t, "three spoken items", 5*time.Second, func() bool { return len(f.provider.spoken()) >= 3 })
	if spoken := f.provider.spoken(); !reflect.DeepEqual(spoken, []string{"part", " complete", "second answer"}) {
		t.Fatalf("spoken=%q", spoken)
	}
}

func TestDirectDelegationFailsOnCancelledTerminal(t *testing.T) {
	target := &targetFixture{session: surface.Session{ID: "target-a", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Name: "Claude", Transport: "browser"}}
	target.stream = func(callback func(surface.StreamEvent)) {
		callback(surface.StreamEvent{ID: "answer", Role: "assistant", Final: true, Kind: "message", Text: "partial"})
		callback(surface.StreamEvent{Kind: "done", Status: "cancelled"})
	}
	f := targetSelected(t, target)
	apply(t, f, Action{Action: "text", AttemptID: "call-a", MessageID: "voice-request-a", Text: "Run the task"})
	testkit.Eventually(t, "delegation failure", 5*time.Second, func() bool { return hasEvent(f.events(), "voice/delegation/failed") })
}

func TestADirectTurnRefusedByTheAPIFailsTheDelegationWithTheRefusal(t *testing.T) {
	refusal := "Claude is out of usage (You've hit your session limit)"
	target := &targetFixture{session: surface.Session{ID: "target-a", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Name: "Claude", Transport: "browser"}}
	target.stream = func(callback func(surface.StreamEvent)) {
		callback(surface.StreamEvent{Kind: "done", Status: "failed", Text: refusal})
	}
	f := targetSelected(t, target)
	apply(t, f, Action{Action: "text", AttemptID: "call-a", MessageID: "voice-request-a", Text: "Run the task"})
	testkit.Eventually(t, "the refused delegation to fail", 5*time.Second, func() bool {
		for _, event := range f.events() {
			if event.Method == "voice/delegation/failed" && strings.Contains(fmt.Sprint(event.Params["error"]), "out of usage") {
				return true
			}
		}
		return false
	})
}

func TestDelegationToClaudePeerDeliversAndSaysItCannotFollowTheReply(t *testing.T) {
	target := &targetFixture{session: surface.Session{ID: "peer-a", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Name: "Peer", Transport: "uds"}, quiet: true}
	f := targetSelected(t, target)
	state, err := f.Apply(Action{Action: "delegate", AttemptID: "call-a", MessageID: "voice-request-a", Text: "Do work"})
	if err != nil || !reflect.DeepEqual(target.sent, []string{"Do work"}) {
		t.Fatalf("err=%v sends=%v", err, target.sent)
	}
	if !strings.Contains(state.Message, "cannot follow this session's reply") || !hasEvent(f.events(), "voice/delegation/held") || hasEvent(f.events(), "voice/delegation/dispatched") {
		t.Fatalf("state=%+v", state)
	}
}

func TestSpokenTranscriptDelegatesToSelectedTargetOnce(t *testing.T) {
	target := &targetFixture{session: surface.Session{ID: "target-a", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Name: "Disposable Codex", Transport: "desktop"}}
	f := targetSelected(t, target)
	spoken := Event{Sequence: 27, Method: "thread/realtime/transcript/done", Params: map[string]any{"role": "user", "text": "Inspect this session"}}
	f.observe(spoken, delegation(28))
	f.observe(spoken, delegation(29))
	testkit.Eventually(t, "the spoken request", 5*time.Second, func() bool { return len(target.sends()) > 0 })
	f.service.Close()
	if sends := target.sends(); !reflect.DeepEqual(sends, []string{"Inspect this session"}) {
		t.Fatalf("spoken transcript was not delivered exactly once: %v", sends)
	}
}

func TestCloseStopsADelegationWatchBeforeReturning(t *testing.T) {
	target := &targetFixture{session: surface.Session{ID: "target-a", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Name: "Disposable Codex", Transport: "desktop"}, streaming: make(chan struct{})}
	f := targetSelected(t, target)
	f.observe(Event{Sequence: 27, Method: "thread/realtime/transcript/done", Params: map[string]any{"role": "user", "text": "Inspect this session"}}, delegation(28))
	select {
	case <-target.streaming:
	case <-time.After(2 * time.Second):
		t.Fatal("the delegation never started watching its target")
	}
	closed := make(chan struct{})
	go func() { f.service.Close(); close(closed) }()
	select {
	case <-closed:
	case <-time.After(2 * time.Second):
		t.Fatal("Close returned before, or never after, stopping the delegation watch")
	}
}

func TestCloseCancelsSpeechStillWaitingOnTheOperator(t *testing.T) {
	target := &targetFixture{session: surface.Session{ID: "target-a", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Name: "Disposable Codex", Transport: "desktop"}}
	target.stream = func(callback func(surface.StreamEvent)) {
		callback(surface.StreamEvent{ID: "answer", Role: "assistant", Final: true, Kind: "message", Text: "The answer."})
	}
	f := targetSelected(t, target)
	speaking := make(chan struct{})
	f.provider.mu.Lock()
	f.provider.speaking, f.provider.speakingText = speaking, "The answer."
	f.provider.mu.Unlock()
	apply(t, f, Action{Action: "text", AttemptID: "call-a", MessageID: "voice-request-a", Text: "Inspect this session"})
	select {
	case <-speaking:
	case <-time.After(2 * time.Second):
		t.Fatal("the delegated answer never reached the operator")
	}
	closed := make(chan struct{})
	go func() { f.service.Close(); close(closed) }()
	select {
	case <-closed:
	case <-time.After(2 * time.Second):
		t.Fatal("Close waited on speech the operator never accepted")
	}
}

func TestSpeechWaitingOnTheOperatorLeavesViewAndActionsResponsive(t *testing.T) {
	target := &targetFixture{session: surface.Session{ID: "target-a", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Name: "Disposable Codex", Transport: "desktop"}}
	target.stream = func(callback func(surface.StreamEvent)) {
		callback(surface.StreamEvent{ID: "answer", Role: "assistant", Final: true, Kind: "message", Text: "The answer."})
	}
	f := targetSelected(t, target)
	f.service.mu.Lock()
	f.service.speechTimeout = 300 * time.Millisecond
	f.service.mu.Unlock()
	speaking := make(chan struct{})
	f.provider.mu.Lock()
	f.provider.speaking, f.provider.speakingText = speaking, "The answer."
	f.provider.mu.Unlock()
	apply(t, f, Action{Action: "text", AttemptID: "call-a", MessageID: "voice-request-a", Text: "Inspect this session"})
	select {
	case <-speaking:
	case <-time.After(2 * time.Second):
		t.Fatal("the delegated answer never reached the operator")
	}
	viewed := make(chan State, 1)
	go func() { viewed <- f.View() }()
	select {
	case v := <-viewed:
		if v.Phase != "connected" || v.Target == nil || v.Target.ID != "target-a" {
			t.Fatalf("view during speech=%+v", v)
		}
	case <-time.After(100 * time.Millisecond):
		t.Fatal("View waited on speech the operator had not accepted")
	}
	acted := make(chan error, 1)
	go func() { _, err := f.Apply(Action{Action: "stop", AttemptID: "call-a"}); acted <- err }()
	select {
	case err := <-acted:
		if err != nil {
			t.Fatal(err)
		}
	case <-time.After(time.Second):
		t.Fatal("a hangup waited on speech the operator had not accepted")
	}
	f.service.Close()
	if v := f.View(); hasEvent(f.events(), "voice/delegation/final") || hasEvent(f.events(), "voice/delegation/final-failed") || v.Phase == "connected" {
		t.Fatalf("speech the hangup cancelled was recorded: %+v", v)
	}
}

func TestCloseWaitsForAnActionInProgressAndRefusesLaterWork(t *testing.T) {
	f := newFixture(t, fixtureOptions{})
	f.service.mu.Lock()
	closed := make(chan struct{})
	go func() { f.service.Close(); close(closed) }()
	select {
	case <-closed:
		t.Fatal("Close returned while an action held the service")
	case <-time.After(100 * time.Millisecond):
	}
	f.service.mu.Unlock()
	select {
	case <-closed:
	case <-time.After(2 * time.Second):
		t.Fatal("Close did not return after the action finished")
	}
	if _, err := f.Apply(Action{Action: "prepare"}); err == nil {
		t.Fatal("an action was accepted after Close")
	}
	f.service.mu.Lock()
	f.service.observe()
	running := f.service.running
	f.service.mu.Unlock()
	if running {
		t.Fatal("event polling started after Close")
	}
}

func TestDynamicVoiceToolsTransferAndReturnThroughSharedState(t *testing.T) {
	target := &targetFixture{session: surface.Session{ID: "target-a", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Name: "Build session", Transport: "desktop"}}
	f := newFixture(t, fixtureOptions{target: target})
	p := f.provider
	connectFixture(t, f)
	f.observe(Event{Method: "item/tool/call", Params: map[string]any{"requestId": "tool-a", "threadId": "operator", "namespace": "agenthail", "tool": "voice_transfer", "arguments": map[string]any{"targetId": "target-a"}}})
	testkit.Eventually(t, "the transfer's answer", 5*time.Second, func() bool { return len(p.answers()) == 1 })
	if got := f.View().Target; got == nil || got.ID != "target-a" {
		t.Fatalf("transfer did not select target: %+v", got)
	}
	p.mu.Lock()
	if len(p.toolCalls) != 1 || !p.toolCalls[0].success || p.toolCalls[0].requestID != "tool-a" || !strings.Contains(p.toolCalls[0].text, "Build session") {
		t.Fatalf("transfer response=%+v", p.toolCalls)
	}
	p.mu.Unlock()
	f.observe(Event{Method: "item/tool/call", Params: map[string]any{"requestId": "tool-b", "threadId": "operator", "namespace": "agenthail", "tool": "voice_return_to_orchestrator", "arguments": map[string]any{}}})
	testkit.Eventually(t, "the return's answer", 5*time.Second, func() bool { return len(p.answers()) == 2 })
	if got := f.View().Target; got != nil {
		t.Fatalf("return did not clear target: %+v", got)
	}
	p.mu.Lock()
	if len(p.toolCalls) != 2 || !p.toolCalls[1].success || p.toolCalls[1].requestID != "tool-b" {
		t.Fatalf("return response=%+v", p.toolCalls)
	}
	p.mu.Unlock()
}

func TestTargetInterruptRequiresConfirmedSelectedTurn(t *testing.T) {
	target := &targetFixture{session: surface.Session{ID: "target-a", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Name: "Build session", Transport: "desktop"}, capabilities: surface.Capabilities{Send: true, Stream: true, Interrupt: true}, observation: &surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "turn-a"}, activeTurnID: "turn-a"}
	f := targetSelected(t, target)
	route := f.View().RouteMove
	apply(t, f, Action{Action: "target-interrupt", AttemptID: "call-a", TargetID: "target-a", RouteMove: &route})
	if v := f.View(); target.interrupts != 1 || target.interruptTurnID != "turn-a" || !hasEventWith(f.events(), "voice/target/interrupt", "turnId", "turn-a") {
		t.Fatalf("interrupts=%d state=%+v", target.interrupts, v)
	}
	target.observation = &surface.TurnObservation{Status: surface.StatusBusy}
	if _, err := f.Apply(Action{Action: "target-interrupt", AttemptID: "call-a", TargetID: "target-a", RouteMove: &route}); err == nil || target.interrupts != 1 {
		t.Fatalf("unconfirmed target was interrupted: err=%v interrupts=%d", err, target.interrupts)
	}
	target.observation = &surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "turn-b"}
	target.capabilities = surface.Capabilities{Send: true, Stream: true}
	if _, err := f.Apply(Action{Action: "target-interrupt", AttemptID: "call-a", TargetID: "target-a", RouteMove: &route}); err == nil || target.interrupts != 1 {
		t.Fatalf("unsupported target was interrupted: err=%v interrupts=%d", err, target.interrupts)
	}
	target.capabilities = surface.Capabilities{Send: true, Stream: true, Interrupt: true}
	target.observation = &surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "turn-a"}
	target.activeTurnID = "turn-b"
	if _, err := f.Apply(Action{Action: "target-interrupt", AttemptID: "call-a", TargetID: "target-a", RouteMove: &route}); err == nil || target.interrupts != 1 {
		t.Fatalf("replacement turn was interrupted: err=%v interrupts=%d", err, target.interrupts)
	}
}

func TestTargetInterruptOnlyStopsTheSessionItWasConfirmedFor(t *testing.T) {
	target := &targetFixture{session: surface.Session{ID: "target-a", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Name: "Build session", Transport: "desktop"}, capabilities: surface.Capabilities{Send: true, Stream: true, Interrupt: true}, observation: &surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "turn-a"}, activeTurnID: "turn-a"}
	f := targetSelected(t, target)
	route := f.View().RouteMove
	stale := route - 1
	for _, stop := range []Action{{AttemptID: "call-a", TargetID: "target-b", RouteMove: &route}, {AttemptID: "call-a", RouteMove: &route}, {AttemptID: "call-a", TargetID: "target-a"}, {AttemptID: "call-a", TargetID: "target-a", RouteMove: &stale}, {AttemptID: "call-earlier", TargetID: "target-a", RouteMove: &route}} {
		stop.Action = "target-interrupt"
		if _, err := f.Apply(stop); err == nil || target.interrupts != 0 {
			t.Fatalf("a stop confirmed for %+v interrupted target-a: err=%v interrupts=%d", stop, err, target.interrupts)
		}
	}
	apply(t, f, Action{Action: "target-interrupt", AttemptID: "call-a", TargetID: "target-a", RouteMove: &route})
	if target.interrupts != 1 {
		t.Fatalf("interrupts=%d", target.interrupts)
	}
}

func TestCorruptStateFailsClosedAndUnknownCreateDoesNotDuplicate(t *testing.T) {
	f, p := fixture(t)
	p.failCreate(surface.DeliveryOutcomeUnknown(errors.New("lost creation reply")))
	for i := 0; i < 2; i++ {
		if _, err := f.Apply(Action{Action: "prepare"}); err == nil {
			t.Fatal("unknown creation accepted")
		}
	}
	if p.creates != 1 {
		t.Fatal("duplicated unknown operator")
	}
	if err := os.WriteFile(f.path, []byte("broken"), 0600); err != nil {
		t.Fatal(err)
	}
	broken := New(f.path, p, nil)
	t.Cleanup(broken.Close)
	if broken.View("phone").Phase != "blocked" {
		t.Fatal("corrupt identity was silently replaced")
	}
}

func TestRealtimeSettingsUseAudioOnlyTargetUpdatesAndNoCredentials(t *testing.T) {
	p := StartParams("operator", "call", "offer", false, "")
	if p["version"] != "v3" || p["outputModality"] != "audio" {
		t.Fatalf("params=%v", p)
	}
	if _, ok := p["codexResponseHandoffMode"]; ok {
		t.Fatal("legacy realtime handoff remains enabled")
	}
	transport := p["transport"].(map[string]any)
	if transport["type"] != "webrtc" || transport["sdp"] != "offer" {
		t.Fatalf("transport=%v", transport)
	}
	for key := range p {
		if strings.Contains(strings.ToLower(key), "token") || strings.Contains(strings.ToLower(key), "apikey") {
			t.Fatal("credential in voice params")
		}
	}
	initial := p["initialItems"].([]map[string]any)
	if text, _ := initial[0]["text"].(string); len(initial) != 1 || initial[0]["role"] != "developer" || !strings.Contains(text, "must be delegated. Never answer one yourself") || !strings.Contains(text, "you have no tools") || strings.Contains(text, "directly with the user") {
		t.Fatalf("an orchestrator call must tell the realtime model to delegate every request: %v", initial)
	}
	if _, ok := p["prompt"]; ok || p["includeStartupContext"] != true {
		t.Fatalf("an orchestrator call replaced Codex's realtime prompt: %v", p)
	}
	bound := StartParams("operator", "call", "offer", true, "")
	prompt, _ := bound["prompt"].(string)
	if !strings.Contains(prompt, "never answer it or make up its outcome") || bound["includeStartupContext"] != false || bound["initialItems"] != nil {
		t.Fatalf("a session-bound call must replace Codex's delegating prompt: %v", bound)
	}
}

func TestDelegationHoldsWhenTargetDoesNotProvideAnAuthoritativeTurnID(t *testing.T) {
	target := &targetFixture{session: surface.Session{ID: "target-a", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Name: "Codex", Transport: "desktop"}, turnID: "target-a", quiet: true}
	f := targetSelected(t, target)
	apply(t, f, Action{Action: "delegate", AttemptID: "call-a", MessageID: "voice-request-a", Text: "Inspect the target"})
	if !hasEventWith(f.events(), "voice/delegation/held", "turnId", "target-a") || hasEvent(f.events(), "voice/delegation/dispatched") {
		t.Fatalf("uncorrelated receipt was not held: %+v", f.events())
	}
	if spoken := f.provider.spoken(); len(spoken) != 0 {
		t.Fatalf("held delegation spoke: %q", spoken)
	}
}

func TestCompletedAnswersAreNotReinjectedAsSessionSpeech(t *testing.T) {
	f, p := fixture(t)
	connectFixture(t, f)
	f.observe(Event{Method: "turn/started", Params: map[string]any{"turn": map[string]any{"id": "current-turn"}}})
	f.observe(Event{Method: "item/completed", Params: map[string]any{"turnId": "current-turn", "item": map[string]any{"id": "final", "type": "agentMessage", "phase": "final_answer", "text": "The selected task replied."}}})
	if requests, _, _ := p.snapshot(); len(requests) != 1 || requests[0] != "thread/realtime/start" {
		t.Fatalf("completed answer was duplicated through a manual request: %v", requests)
	}
}

func TestDisconnectedPhoneWatchdogRequestsAudioStopWithoutDeadlock(t *testing.T) {
	f, p := fixture(t)
	startFixture(t, f)
	f.advance(39 * time.Second)
	f.tick()
	if requests, _, _ := p.snapshot(); len(requests) != 1 {
		t.Fatalf("watchdog fired before the phone timeout: %v", requests)
	}
	f.advance(2 * time.Second)
	f.tick()
	requests, interrupts, _ := p.snapshot()
	if !reflect.DeepEqual(requests, []string{"thread/realtime/start", "thread/realtime/stop"}) || interrupts != 0 {
		t.Fatalf("watchdog requests=%v interrupts=%d", requests, interrupts)
	}
	if v := f.View(); v.Phase != "stopping" {
		t.Fatalf("hangup not represented: %+v", v)
	}
}

func TestNativeHeartbeatValidatesOwnerAndAttemptBeforeRenewing(t *testing.T) {
	tests := []struct {
		name  string
		owner string
		try   Action
	}{
		{name: "foreign owner", owner: "other-phone", try: Action{Action: "heartbeat", AttemptID: "call-a"}},
		{name: "stale attempt", owner: "phone", try: Action{Action: "heartbeat", AttemptID: "old-call"}},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			f, p := fixture(t)
			connectFixture(t, f)
			apply(t, f, Action{Action: "heartbeat", AttemptID: "call-a"})
			f.advance(39 * time.Second)
			if _, err := f.service.Apply(context.Background(), tt.owner, tt.try); err == nil {
				t.Fatal("invalid heartbeat was accepted")
			}
			f.advance(2 * time.Second)
			f.tick()
			requests, _, _ := p.snapshot()
			if !reflect.DeepEqual(requests, []string{"thread/realtime/start", "thread/realtime/stop"}) {
				t.Fatalf("invalid heartbeat renewed liveness: %v", requests)
			}
		})
	}
}

func TestNativeHeartbeatSustainsCallAndPollingDoesNotOnceEnrolled(t *testing.T) {
	f, p := fixture(t)
	connectFixture(t, f)
	apply(t, f, Action{Action: "heartbeat", AttemptID: "call-a"})
	f.advance(39 * time.Second)
	f.tick()
	apply(t, f, Action{Action: "heartbeat", AttemptID: "call-a"})
	f.advance(39 * time.Second)
	f.tick()
	if requests, _, _ := p.snapshot(); !reflect.DeepEqual(requests, []string{"thread/realtime/start"}) {
		t.Fatalf("heartbeats did not sustain the call: %v", requests)
	}
	for range 4 {
		f.advance(10 * time.Second)
		f.View()
		f.tick()
	}
	if requests, _, _ := p.snapshot(); len(requests) < 2 || requests[1] != "thread/realtime/stop" {
		t.Fatalf("state polling kept an enrolled call alive: %v", requests)
	}
}

func TestNativeHeartbeatExpiryPreservesTerminalReason(t *testing.T) {
	f, p := fixture(t)
	connectFixture(t, f)
	apply(t, f, Action{Action: "heartbeat", AttemptID: "call-a"})
	f.advance(41 * time.Second)
	f.tick()
	if requests, _, _ := p.snapshot(); !reflect.DeepEqual(requests, []string{"thread/realtime/start", "thread/realtime/stop"}) {
		t.Fatalf("expiry did not request audio stop: %v", requests)
	}
	if got := f.View(); got.Phase != "stopping" || got.TerminalReason != "phone_disconnected" {
		t.Fatalf("expiry reason was not exposed: %+v", got)
	}
	f.observe(Event{Method: "thread/realtime/closed", Params: map[string]any{}})
	if got := f.View(); got.Phase != "ended" || got.TerminalReason != "phone_disconnected" {
		t.Fatalf("terminal reason was not preserved: %+v", got)
	}
	waitForRelease(t, p, "operator")
}

func TestAnUnconfirmedHangupAfterAPhoneDisconnectGivesUpAndReleasesTheCall(t *testing.T) {
	f, p := fixture(t)
	connectFixture(t, f)
	apply(t, f, Action{Action: "heartbeat", AttemptID: "call-a"})
	f.advance(41 * time.Second)
	f.tick()
	f.advance(10 * time.Second)
	f.tick()
	if requests, _, _ := p.snapshot(); len(requests) != 2 {
		t.Fatalf("a disconnect asked for more than one hangup: %v", requests)
	}
	if releases := p.released(); len(releases) != 0 {
		t.Fatalf("the call was released before Codex confirmed the hangup: %v", releases)
	}
	f.advance(21 * time.Second)
	f.tick()
	if got := f.View(); got.Phase != "unknown" || !strings.Contains(got.Message, "did not confirm") || !strings.Contains(got.Message, "orchestrator conversation") || strings.Contains(got.Message, "operator") {
		t.Fatalf("view=%+v", got)
	}
	waitForRelease(t, p, "operator")
}

func TestClosingTheServiceReleasesTheCall(t *testing.T) {
	f, p := fixture(t)
	connectFixture(t, f)
	f.service.Close()
	if releases := p.released(); len(releases) == 0 || releases[len(releases)-1] != "operator" {
		t.Fatalf("shutdown kept the call's event source: %v", releases)
	}
}

func (p *fixtureProvider) answers() []string {
	p.mu.Lock()
	defer p.mu.Unlock()
	var ids []string
	for _, call := range p.toolCalls {
		ids = append(ids, call.requestID)
	}
	return ids
}

func waitForRelease(t *testing.T, p *fixtureProvider, threadID string) {
	t.Helper()
	deadline := time.Now().Add(time.Second)
	for time.Now().Before(deadline) {
		if releases := p.released(); len(releases) > 0 && releases[len(releases)-1] == threadID {
			return
		}
		time.Sleep(5 * time.Millisecond)
	}
	t.Fatalf("the call's event source was not released: %v", p.released())
}

func TestSDPRequiresMatchingStartAndEventLossPreventsReattachment(t *testing.T) {
	f, _ := fixture(t)
	startFixture(t, f)
	f.observe(Event{Method: "thread/realtime/started", Params: map[string]any{"realtimeSessionId": "old-call"}}, Event{Method: "thread/realtime/sdp", Params: map[string]any{"sdp": "v=0 old"}})
	if f.View().SDP != "" {
		t.Fatal("accepted an unbound SDP")
	}
	f.loseEvents(Event{Method: "thread/realtime/started", Params: map[string]any{"realtimeSessionId": "call-a"}}, Event{Method: "thread/realtime/sdp", Params: map[string]any{"sdp": "v=0 untrusted"}})
	if v := f.View(); v.Phase != "unknown" || v.SDP != "" || !hasEvent(f.events(), callLogGap) {
		t.Fatalf("loss not surfaced: %+v", v)
	}
}

func TestPersistenceFailureDoesNotPreventAudioTeardown(t *testing.T) {
	f, p := fixture(t)
	startFixture(t, f)
	dir := filepath.Dir(f.path)
	if err := os.Chmod(dir, 0500); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.Chmod(dir, 0700) })
	f.observe(Event{Method: "thread/realtime/started", Params: map[string]any{"realtimeSessionId": "call-a"}})
	if v := f.View(); v.Phase != "blocked" {
		t.Fatalf("persistence failure hidden: %+v", v)
	}
	if _, err := f.Apply(Action{Action: "text", AttemptID: "call-a", MessageID: "m", Text: "hello"}); err == nil {
		t.Fatal("non-teardown action accepted with unpersistable state")
	}
	if _, err := f.Apply(Action{Action: "stop", AttemptID: "call-a"}); err == nil {
		t.Fatal("persistence failure hidden from hangup")
	}
	if requests, _, _ := p.snapshot(); !reflect.DeepEqual(requests, []string{"thread/realtime/start", "thread/realtime/stop"}) {
		t.Fatalf("audio teardown skipped: %v", requests)
	}
}

func TestAStartWhoseStateCannotBeSavedReleasesTheCall(t *testing.T) {
	f, p := fixture(t)
	apply(t, f, Action{Action: "prepare"})
	dir := filepath.Dir(f.path)
	if err := os.Chmod(dir, 0500); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.Chmod(dir, 0700) })
	if _, err := f.Apply(Action{Action: "start", AttemptID: "call-a", SDP: "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\n"}); err == nil {
		t.Fatal("a start with unpersistable state was accepted")
	}
	waitForRelease(t, p, "operator")
	if requests, _, _ := p.snapshot(); len(requests) != 0 {
		t.Fatalf("realtime was started with unpersistable state: %v", requests)
	}
	f.service.mu.Lock()
	running := f.service.running
	f.service.mu.Unlock()
	if running {
		t.Fatal("an observer started for a call that never started")
	}
}

func TestAnOperatorCreatedWithOtherToolsSaysOnceThatANewConversationGetsTheCurrentOnes(t *testing.T) {
	f, _ := fixture(t)
	if v := apply(t, f, Action{Action: "prepare"}); v.Message != "" {
		t.Fatalf("a current operator was told to start over: %q", v.Message)
	}
	f.service.Close()
	data, err := os.ReadFile(f.path)
	if err != nil {
		t.Fatal(err)
	}
	var saved map[string]any
	if err := json.Unmarshal(data, &saved); err != nil {
		t.Fatal(err)
	}
	delete(saved["state"].(map[string]any), "toolsDigest")
	if data, err = json.Marshal(saved); err != nil || os.WriteFile(f.path, data, 0o600) != nil {
		t.Fatal(err)
	}

	older := newFixture(t, fixtureOptions{path: f.path})
	if v := older.View(); v.Message != toolsOutdatedNotice || v.MessageLevel != "" {
		t.Fatalf("message=%q level=%q", v.Message, v.MessageLevel)
	}
	connectFixture(t, older)
	if v := older.View(); v.Message != toolsOutdatedNotice {
		t.Fatalf("message during the call=%q", v.Message)
	}
	older.observe(Event{Method: "thread/realtime/error", Params: map[string]any{"message": "Realtime audio failed."}})
	if v := older.View(); !strings.HasPrefix(v.Message, "Realtime audio failed.") || !strings.HasSuffix(v.Message, toolsOutdatedNotice) || v.MessageLevel != "error" {
		t.Fatalf("another message hid the notice: %q", v.Message)
	}
	hangUp(t, older)
	if v := older.View(); strings.Contains(v.Message, toolsOutdatedNotice) {
		t.Fatal("the notice outlived the call it was shown in")
	}
	older.service.Close()
	if v := newFixture(t, fixtureOptions{path: f.path}).View(); strings.Contains(v.Message, toolsOutdatedNotice) {
		t.Fatal("the notice came back after a restart")
	}
}

func TestCodexsRefusalOfAToolAnswerIsKeptOnItsOperatorAcrossARestart(t *testing.T) {
	f, p := fixture(t)
	connectFixture(t, f)
	p.mu.Lock()
	p.respondErr = errors.New("renderer gone")
	p.mu.Unlock()
	f.observe(Event{Method: "item/tool/call", Params: map[string]any{"requestId": "tool-a", "threadId": "operator", "namespace": "agenthail", "tool": "voice_return_to_orchestrator", "arguments": map[string]any{}}})
	const refusal = "Voice tool response could not be returned to Codex: renderer gone"
	testkit.Eventually(t, "the refusal", 5*time.Second, func() bool { return strings.Contains(f.View().Message, refusal) })
	hangUp(t, f)
	f.service.Close()
	restarted := New(f.path, p, nil)
	t.Cleanup(restarted.Close)
	if got := restarted.View("phone").Message; !strings.Contains(got, refusal) {
		t.Fatalf("after restart message=%q", got)
	}
}

func TestACallStartCodexRefusesEndsTheCallWithTheReason(t *testing.T) {
	f, provider := fixture(t)
	apply(t, f, Action{Action: "prepare"})
	provider.failRequests(&RejectedError{Reason: "Codex on this host is not signed in. Run 'codex login' on this host."})
	if _, err := f.Apply(Action{Action: "start", AttemptID: "call-a", SDP: "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\n"}); err == nil {
		t.Fatal("a refused start was accepted")
	}
	view := f.View()
	if view.Phase != "ended" || view.TerminalReason != "start_rejected" || !strings.Contains(view.Message, "codex login") {
		t.Fatalf("view=%+v", view)
	}
	waitForRelease(t, provider, "operator")
	provider.failRequests(nil)
	if _, err := f.Apply(Action{Action: "start", AttemptID: "call-b", SDP: "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\n"}); err != nil {
		t.Fatalf("the next call was refused after a definite rejection: %v", err)
	}
}

func TestEachCallStartsWithOnlyItsOwnEvents(t *testing.T) {
	f, _ := fixture(t)
	connectFixture(t, f)
	hangUp(t, f)
	if len(f.events()) == 0 {
		t.Fatal("the first call recorded no events")
	}
	apply(t, f, Action{Action: "start", AttemptID: "call-b", SDP: "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\n"})
	if events := f.events(); len(events) != 1 || events[0].Method != callLogStarted {
		t.Fatalf("a new call kept the previous call's events: %+v", events)
	}
	f.observe(
		Event{Method: "thread/realtime/item/started", Params: map[string]any{"realtimeSessionId": "call-a", "item": "late"}},
		Event{Method: "thread/realtime/started", Params: map[string]any{"realtimeSessionId": "call-b"}},
		Event{Method: "thread/realtime/item/started", Params: map[string]any{"realtimeSessionId": "call-b", "item": "current"}},
	)
	var kept []string
	for _, event := range f.events() {
		kept = append(kept, fmt.Sprint(event.Method, " ", event.Params["realtimeSessionId"]))
	}
	if strings.Join(kept, ",") != "voice/call/started <nil>,thread/realtime/started call-b,thread/realtime/item/started call-b" {
		t.Fatalf("events=%v", kept)
	}
}
