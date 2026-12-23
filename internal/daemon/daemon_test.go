package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/signin"

	"github.com/zm2231/agenthail/internal/dashconfig"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/registry/registrytest"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/browsercookie"
	"github.com/zm2231/agenthail/internal/surface/claudesurface"
	"github.com/zm2231/agenthail/internal/surface/claudesurface/claudetest"
	"github.com/zm2231/agenthail/internal/surface/surfacetest"
)

type daemonSurface struct {
	mu            sync.Mutex
	kind          surface.SurfaceKind
	sessions      map[string]surface.Session
	resolveStalls bool
	observations  map[string]*surface.TurnObservation
	accepted      bool
	notice        string
	nilResult     bool
	sent          []string
	messageIDs    []string
	steered       []string
	steeredAs     []string
	models        []string
	modelOptions  []surface.ModelOption
	listCalls     atomic.Int32
	rejectBusy    bool
	sendErr       error
	turnID        string
	observeErr    error
	listErr       error
	observeCalls  atomic.Int32
	transcripts   map[string]string
	limitFails    map[string]bool
	limitRules    int
	limitReads    atomic.Int32
	listings      atomic.Int32
	startOptions  []surface.SessionStartOptions
	startCeilings []json.RawMessage
	startErr      error
	startRefused  error
	// openUnconfirmed returns the session before it is recorded, as a
	// starter does whose open the provider never confirmed.
	openUnconfirmed error
	startHook       func()
	firstTurn       func()
	unrecordable    bool
	caps            surface.Capabilities
	streamEvents    []surface.StreamEvent
	streamErr       error
	contextUsage    *surface.ContextUsage
	searchResults   []surface.SessionSearchResult
	searchErr       error
	compactCalls    atomic.Int32
	compactRelease  <-chan struct{}
	compactErr      error
}

type runtimeDaemonSurface struct {
	*daemonSurface
	ensureCalls atomic.Int32
	ensureErr   error
}

type accessDaemonSurface struct {
	*daemonSurface
	ensureCalls atomic.Int32
}

func (f *accessDaemonSurface) EnsureWritable(context.Context, *surface.Session) error {
	f.ensureCalls.Add(1)
	return nil
}

type refreshAwareClaudeSurface struct {
	*daemonSurface
	liveLastActive time.Time
}

type transportRefreshingSurface struct {
	*daemonSurface
}

func (f *transportRefreshingSurface) Observe(_ context.Context, session *surface.Session) (*surface.TurnObservation, error) {
	session.Source = "vscode"
	session.Transport = "desktop"
	return &surface.TurnObservation{Status: surface.StatusIdle}, nil
}

type failingClaudeListSurface struct {
	*daemonSurface
}

func (f *failingClaudeListSurface) List(context.Context) ([]surface.Session, error) {
	return nil, errors.New("Claude session metadata unavailable")
}

func (f *refreshAwareClaudeSurface) Observe(_ context.Context, session *surface.Session) (*surface.TurnObservation, error) {
	if session.Status == surface.StatusBusy && session.LastActive.Equal(f.liveLastActive) {
		return &surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "live"}, nil
	}
	return &surface.TurnObservation{Status: surface.StatusIdle}, nil
}

type healthDaemonSurface struct {
	*daemonSurface
	healthErr error
	runtime   surface.RuntimeStatus
}

func (f *healthDaemonSurface) Health(context.Context) error {
	return f.healthErr
}

func (f *healthDaemonSurface) RuntimeStatus(context.Context) surface.RuntimeStatus {
	return f.runtime
}

func (f *runtimeDaemonSurface) EnsureRuntime(context.Context) error {
	f.ensureCalls.Add(1)
	return f.ensureErr
}

func (f *daemonSurface) Name() surface.SurfaceKind {
	if f.kind != "" {
		return f.kind
	}
	return surface.KindCodex
}

func (f *daemonSurface) RuntimeKinds() []surface.RuntimeKind {
	return surfacetest.RuntimeKinds(f.Name())
}
func (f *daemonSurface) List(context.Context) ([]surface.Session, error) {
	f.listCalls.Add(1)
	if f.listErr != nil {
		return nil, f.listErr
	}
	result := make([]surface.Session, 0, len(f.sessions))
	for _, session := range f.sessions {
		result = append(result, f.carried(session))
	}
	return result, nil
}

// carried stamps the runtime kind the real adapter would, for sessions a test
// set up without one.
func (f *daemonSurface) carried(session surface.Session) surface.Session {
	if session.RuntimeKind == "" {
		session.RuntimeKind = f.RuntimeKinds()[0]
	}
	return session
}
func (f *daemonSurface) Resolve(ctx context.Context, id string) (*surface.Session, error) {
	if f.resolveStalls {
		<-ctx.Done()
		return nil, ctx.Err()
	}
	session, ok := f.sessions[id]
	if !ok {
		return nil, fmt.Errorf("not found")
	}
	session = f.carried(session)
	return &session, nil
}
func (f *daemonSurface) SearchSessions(context.Context, string, int, func(surface.SessionSearchResult)) ([]surface.SessionSearchResult, error) {
	return f.searchResults, f.searchErr
}
func (f *daemonSurface) Observe(_ context.Context, session *surface.Session) (*surface.TurnObservation, error) {
	f.observeCalls.Add(1)
	if f.observeErr != nil {
		return nil, f.observeErr
	}
	return f.observations[session.ID], nil
}

func TestScanBacksOffFailingRelayOnlySessionsAndRecovers(t *testing.T) {
	d, registry, fake, from, to := daemonFixture(t)
	to.Status = surface.StatusOffline
	if err := registry.RecordObservedSession(to); err != nil {
		t.Fatal(err)
	}
	if _, err := registry.AddRoute(from.ID, to.ID, ".*"); err != nil {
		t.Fatal(err)
	}
	fake.observeErr = errors.New("desktop bridge unavailable")
	d.scanAndRelay(t.Context())
	d.scanAndRelay(t.Context())
	if got := fake.observeCalls.Load(); got != 1 {
		t.Fatalf("observation calls=%d, want one during backoff", got)
	}
	if err := registry.QueueMessage(from.ID, "deliver after recovery"); err != nil {
		t.Fatal(err)
	}
	d.scanAndRelay(t.Context())
	if got := fake.observeCalls.Load(); got != 2 {
		t.Fatalf("observation calls=%d, queued work must bypass backoff", got)
	}
	d.retryMu.Lock()
	retry := d.observeRetry[from.ID]
	retry.retryAt = time.Now().Add(-time.Millisecond)
	d.observeRetry[from.ID] = retry
	d.retryMu.Unlock()
	fake.observeErr = nil
	fake.observations[from.ID] = &surface.TurnObservation{Status: surface.StatusIdle}
	d.scanAndRelay(t.Context())
	if got := fake.observeCalls.Load(); got != 3 {
		t.Fatalf("observation calls=%d, want recovery attempt", got)
	}
	if _, found := d.observeRetry[from.ID]; found {
		t.Fatal("successful observation did not clear backoff")
	}
}

func (f *daemonSurface) Send(ctx context.Context, session *surface.Session, message string) (*surface.SendResult, error) {
	if f.rejectBusy && session.Status == surface.StatusBusy {
		return &surface.SendResult{Accepted: false}, nil
	}
	f.mu.Lock()
	f.sent = append(f.sent, message)
	f.messageIDs = append(f.messageIDs, surface.MessageUUID(ctx))
	f.mu.Unlock()
	if f.nilResult {
		return nil, nil
	}
	if f.sendErr != nil {
		return nil, f.sendErr
	}
	turnID := f.turnID
	if turnID == "" {
		turnID = "turn"
	}
	return &surface.SendResult{UUID: turnID, Accepted: f.accepted, Notice: f.notice}, nil
}
func (f *daemonSurface) SendWithOptions(ctx context.Context, session *surface.Session, message string, options surface.SendOptions) (*surface.SendResult, error) {
	if f.rejectBusy && session.Status == surface.StatusBusy {
		return &surface.SendResult{Accepted: false}, nil
	}
	f.mu.Lock()
	f.sent = append(f.sent, message)
	f.messageIDs = append(f.messageIDs, surface.MessageUUID(ctx))
	f.mu.Unlock()
	if f.nilResult {
		return nil, nil
	}
	f.models = append(f.models, options.Model)
	if f.sendErr != nil {
		return nil, f.sendErr
	}
	turnID := f.turnID
	if turnID == "" {
		turnID = "turn"
	}
	return &surface.SendResult{UUID: turnID, Accepted: f.accepted, Notice: f.notice}, nil
}
func (f *daemonSurface) StartSession(ctx context.Context, options surface.SessionStartOptions) (*surface.Session, *surface.SendResult, error) {
	f.startOptions = append(f.startOptions, options)
	f.mu.Lock()
	f.messageIDs = append(f.messageIDs, surface.MessageUUID(ctx))
	f.mu.Unlock()
	f.startCeilings = append(f.startCeilings, surface.StartCeiling(ctx))
	if f.startRefused != nil {
		return nil, nil, f.startRefused
	}
	if hook := f.startHook; hook != nil {
		f.startHook = nil
		hook()
	}
	session := &surface.Session{ID: "started", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexAppServer, Name: "Started conversation", Cwd: options.Cwd, Status: surface.StatusBusy, Source: "appServer", Transport: "managed", LastActive: time.Now()}
	f.sessions[session.ID] = *session
	if f.openUnconfirmed != nil {
		return session, nil, f.openUnconfirmed
	}
	ready := *session
	if f.unrecordable {
		ready.RuntimeKind = ""
	}
	if err := surface.SessionReady(ctx, ready); err != nil {
		return session, nil, err
	}
	if f.firstTurn != nil {
		f.firstTurn()
	}
	if f.startErr != nil {
		return session, nil, f.startErr
	}
	return session, &surface.SendResult{UUID: "started-turn", Accepted: true}, nil
}
func (*daemonSurface) Reply(context.Context, *surface.Session, int) (*surface.ReplyResult, error) {
	return nil, nil
}
func (*daemonSurface) Tail(context.Context, *surface.Session, int) ([]surface.Exchange, error) {
	return nil, nil
}
func (f *daemonSurface) Stream(_ context.Context, _ *surface.Session, _ string, onEvent func(surface.StreamEvent), _ time.Duration) error {
	for _, event := range f.streamEvents {
		onEvent(event)
	}
	return f.streamErr
}
func (*daemonSurface) GoalSet(context.Context, *surface.Session, string) error { return nil }
func (*daemonSurface) GoalClear(context.Context, *surface.Session) error       { return nil }
func (*daemonSurface) GoalGet(context.Context, *surface.Session) (*surface.GoalState, error) {
	return nil, nil
}
func (f *daemonSurface) Compact(ctx context.Context, _ *surface.Session) error {
	f.compactCalls.Add(1)
	if f.compactRelease != nil {
		select {
		case <-f.compactRelease:
		case <-ctx.Done():
			return ctx.Err()
		}
	}
	return f.compactErr
}
func (*daemonSurface) Model(context.Context, *surface.Session, string) (string, error) {
	return "", nil
}
func (f *daemonSurface) Models(context.Context) ([]surface.ModelOption, error) {
	return f.modelOptions, nil
}
func (*daemonSurface) Interrupt(context.Context, *surface.Session) error { return nil }
func (f *daemonSurface) Steer(ctx context.Context, _ *surface.Session, message string) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.steered = append(f.steered, message)
	f.messageIDs = append(f.messageIDs, surface.MessageUUID(ctx))
	f.steeredAs = append(f.steeredAs, surface.LabelSender(ctx, message))
	return nil
}

func (f *daemonSurface) sentMessages() []string {
	f.mu.Lock()
	defer f.mu.Unlock()
	return slices.Clone(f.sent)
}
func (f *daemonSurface) Capabilities() surface.Capabilities { return f.caps }
func (f *daemonSurface) ContextUsage(context.Context, *surface.Session) (*surface.ContextUsage, error) {
	return f.contextUsage, nil
}

func daemonFixture(t *testing.T) (*Daemon, *registry.Registry, *daemonSurface, surface.Session, surface.Session) {
	t.Helper()
	r, err := registry.Open(registrytest.Path(t))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { r.Close() })
	from := surface.Session{ID: "from", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusIdle, Source: "vscode", Transport: "desktop"}
	to := surface.Session{ID: "to", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusIdle, Source: "vscode", Transport: "desktop"}
	if err := r.RecordObservedSession(from); err != nil {
		t.Fatal(err)
	}
	if err := r.RecordObservedSession(to); err != nil {
		t.Fatal(err)
	}
	fake := &daemonSurface{sessions: map[string]surface.Session{"from": from, "to": to}, observations: map[string]*surface.TurnObservation{}, accepted: true}
	return newTestDaemon(t, r, []surface.Surface{fake}), r, fake, from, to
}

func TestObservationPersistsRefreshedCodexTransport(t *testing.T) {
	d, r, base, _, target := daemonFixture(t)
	target.Source = "agenthail"
	target.Transport = "managed"
	if err := r.RecordObservedSession(target); err != nil {
		t.Fatal(err)
	}
	adapter := &transportRefreshingSurface{daemonSurface: base}
	d.Surfaces = []surface.Surface{adapter}
	if err := r.QueueMessage(target.ID, "deliver after Desktop refresh"); err != nil {
		t.Fatal(err)
	}
	d.scanAndRelay(t.Context())
	stored, err := r.Session(target.ID)
	if err != nil || stored.Source != "vscode" || stored.Transport != "desktop" {
		t.Fatalf("stored=%+v err=%v", stored, err)
	}
	if r.QueueCount(target.ID) != 0 || len(base.sent) != 1 {
		t.Fatalf("pending=%d sent=%v", r.QueueCount(target.ID), base.sent)
	}
}

func TestBusySteerRelayUsesDurableQueueUntilOutbox(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	if err := dashconfig.Save(dashconfig.Config{BusyDelivery: "steer"}); err != nil {
		t.Fatal(err)
	}
	d, r, fake, from, to := daemonFixture(t)
	to.Status = surface.StatusBusy
	if err := r.RecordObservedSession(to); err != nil {
		t.Fatal(err)
	}
	fake.caps = surface.Capabilities{Send: true, Steer: true}
	if err := r.RecordSessionOrigin(registry.OriginOf(to.ID, from.ID)); err != nil {
		t.Fatal(err)
	}
	if _, err := r.AddRoute(from.ID, to.ID, ".*"); err != nil {
		t.Fatal(err)
	}
	d.fireRelays(&from, "relay-turn", 0, "forwarded reply")
	if len(fake.steered) != 0 {
		t.Fatalf("relay steered before outbox: %v", fake.steered)
	}
	item, err := r.QueueItem(1, nil)
	if err != nil || item.BusyDelivery != "" {
		t.Fatalf("item=%+v err=%v, want the relay to follow the live policy", item, err)
	}
	d.drainSteerMessageQueue(t.Context(), fake, &to)
	if len(fake.steered) != 1 || r.QueueCount(to.ID) != 0 {
		t.Fatalf("steered=%v queued=%d", fake.steered, r.QueueCount(to.ID))
	}
}

func TestObservationKeepsQueueItemsBlockedWhileSteerIsPending(t *testing.T) {
	d, r, fake, _, to := daemonFixture(t)
	fake.caps = surface.Capabilities{Send: true, Steer: true}
	if _, err := r.QueueMessageWithOptions(to.ID, "ordinary queued", "queue:1", surface.SendOptions{BusyDelivery: "queue"}); err != nil {
		t.Fatal(err)
	}
	if _, err := r.QueueMessageWithOptions(to.ID, "steer queued", "steer:1", surface.SendOptions{BusyDelivery: "steer"}); err != nil {
		t.Fatal(err)
	}
	for _, observation := range []*surface.TurnObservation{
		{Status: surface.StatusUnknown},
		{Status: surface.StatusOffline},
		{Status: surface.StatusIdle, ActiveTurnID: "still-running"},
	} {
		fake.observations[to.ID] = observation
		d.observeSession(t.Context(), fake, &to)
		if len(fake.sent) != 0 || len(fake.steered) != 0 || r.QueueCount(to.ID) != 2 {
			t.Fatalf("status=%s active=%q sent=%v steered=%v queued=%d", observation.Status, observation.ActiveTurnID, fake.sent, fake.steered, r.QueueCount(to.ID))
		}
	}
	fake.observations[to.ID] = &surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "turn-busy"}
	d.observeSession(t.Context(), fake, &to)
	if len(fake.sent) != 0 || len(fake.steered) != 1 || fake.steered[0] != "steer queued" || r.QueueCount(to.ID) != 1 {
		t.Fatalf("busy sent=%v steered=%v queued=%d", fake.sent, fake.steered, r.QueueCount(to.ID))
	}
}

func TestRelayOutboxPreservesOptionsWhenBusySteerIsConfigured(t *testing.T) {
	d, r, fake, _, to := daemonFixture(t)
	to.Status = surface.StatusBusy
	if err := r.RecordObservedSession(to); err != nil {
		t.Fatal(err)
	}
	fake.caps = surface.Capabilities{Send: true, Steer: true}
	queueID, err := r.QueueRelayMessageWithOptions(to.ID, "relay with options", "relay:options", 1, surface.SendOptions{Model: "model-a", BusyDelivery: "steer", TurnOptions: surface.TurnOptions{ServiceTier: "fast"}})
	if err != nil {
		t.Fatal(err)
	}
	item, err := r.QueueItem(queueID, nil)
	if err != nil || item.BusyDelivery != "queue" {
		t.Fatalf("item=%+v err=%v", item, err)
	}
	d.drainMessageQueue(t.Context(), fake, &to)
	if len(fake.steered) != 0 || len(fake.models) != 1 || fake.models[0] != "model-a" || r.QueueCount(to.ID) != 0 {
		t.Fatalf("steered=%v models=%v queued=%d", fake.steered, fake.models, r.QueueCount(to.ID))
	}
}

func TestObservationPublishesOnlyWhenRuntimeStateChanges(t *testing.T) {
	d, _, fake, from, _ := daemonFixture(t)
	fake.observations["from"] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "turn-1"}
	d.observeSession(t.Context(), fake, &from)
	firstCount := len(d.events.history)
	if firstCount == 0 {
		t.Fatal("baseline observation did not publish")
	}
	d.observeSession(t.Context(), fake, &from)
	if len(d.events.history) != firstCount {
		t.Fatalf("unchanged observation published %d additional event(s)", len(d.events.history)-firstCount)
	}
	fake.observations["from"] = &surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "turn-2", CompletedTurnID: "turn-1"}
	d.observeSession(t.Context(), fake, &from)
	if len(d.events.history) != firstCount+1 {
		t.Fatalf("changed observation events=%d want=%d", len(d.events.history), firstCount+1)
	}
}

func TestAcceptedDeliveryMakesFirstCompletionObservable(t *testing.T) {
	d, r, fake, from, _ := daemonFixture(t)
	if _, err := r.AddRoute("from", "to", ".*"); err != nil {
		t.Fatal(err)
	}
	if err := r.PrepareRelaySource(context.Background(), fake, &from, registry.HandoffTurnFinished); err != nil {
		t.Fatal(err)
	}
	if err := r.MarkDeliveryStarted(from.ID, "request-1", ""); err != nil {
		t.Fatal(err)
	}
	fake.accepted = false
	fake.observations[from.ID] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "response-1", Reply: &surface.ReplyResult{Text: "done", Done: true}}
	d.observeSession(t.Context(), fake, &from)
	if count := r.QueueCount("to"); count != 1 {
		t.Fatalf("first completion was only baselined: queued=%d", count)
	}
}

func TestAcceptedDeliveryDoesNotRelayPreviousCompletion(t *testing.T) {
	d, r, fake, from, _ := daemonFixture(t)
	if _, err := r.AddRoute("from", "to", ".*"); err != nil {
		t.Fatal(err)
	}
	if err := r.MarkDeliveryStarted(from.ID, "request-1", ""); err != nil {
		t.Fatal(err)
	}
	fake.observations[from.ID] = &surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "request-1", CompletedTurnID: "previous", Reply: &surface.ReplyResult{Text: "old", Done: true}}
	d.observeSession(t.Context(), fake, &from)
	if count := r.QueueCount("to"); count != 0 {
		t.Fatalf("preexisting completion relayed: queued=%d", count)
	}
	fake.observations[from.ID] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "response-1", Reply: &surface.ReplyResult{Text: "new", Done: true}}
	d.observeSession(t.Context(), fake, &from)
	if count := r.QueueCount("to"); count != 1 {
		t.Fatalf("new completion not relayed: queued=%d", count)
	}
}

func TestCodexCompletionReconcilesMatchingDeliveryIntent(t *testing.T) {
	daemon, r, fake, from, _ := daemonFixture(t)
	from.Surface = surface.KindCodex
	from.RuntimeKind = surface.RuntimeCodexDesktop
	if err := r.RecordObservedSession(from); err != nil {
		t.Fatal(err)
	}
	if err := r.RecordObservedSession(surface.Session{ID: "sender", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop}); err != nil {
		t.Fatal(err)
	}
	intent, err := r.RecordDeliveryIntent(registry.DeliveryIntentInput{SenderSessionID: "sender", TargetSessionID: from.ID, ProviderKey: "turn-next", Status: registry.DeliveryIntentSent, Evidence: surface.EvidenceDelivered})
	if err != nil {
		t.Fatal(err)
	}
	fake.observations[from.ID] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "turn-before", Reply: &surface.ReplyResult{Done: true}}
	daemon.observeSession(t.Context(), fake, &from)
	fake.observations[from.ID] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "turn-next", Reply: &surface.ReplyResult{Done: true}}
	daemon.observeSession(t.Context(), fake, &from)
	stored, err := r.DeliveryIntent(intent.ID)
	if err != nil || stored.Status != registry.DeliveryIntentDelivered {
		t.Fatalf("intent=%+v err=%v", stored, err)
	}
}

func TestFailedCodexCompletionDoesNotReconcileDeliveryIntent(t *testing.T) {
	daemon, r, fake, from, _ := daemonFixture(t)
	if err := r.RecordObservedSession(surface.Session{ID: "sender", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop}); err != nil {
		t.Fatal(err)
	}
	intent, err := r.RecordDeliveryIntent(registry.DeliveryIntentInput{SenderSessionID: "sender", TargetSessionID: from.ID, ProviderKey: "turn-failed", Status: registry.DeliveryIntentSent, Evidence: surface.EvidenceDelivered})
	if err != nil {
		t.Fatal(err)
	}
	fake.observations[from.ID] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "turn-before", Reply: &surface.ReplyResult{Done: true}}
	daemon.observeSession(t.Context(), fake, &from)
	fake.observations[from.ID] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "turn-failed", Reply: &surface.ReplyResult{Done: true, Error: "model error"}}
	daemon.observeSession(t.Context(), fake, &from)
	stored, err := r.DeliveryIntent(intent.ID)
	if err != nil || stored.Status != registry.DeliveryIntentSent {
		t.Fatalf("intent=%+v err=%v", stored, err)
	}
}

func TestClaudeCompletionReconcilesOnlyByInputEnvelope(t *testing.T) {
	daemon, r, fake, from, _ := daemonFixture(t)
	from.Surface = surface.KindClaude
	from.RuntimeKind = surface.RuntimeClaudeCLI
	if err := r.RecordObservedSession(from); err != nil {
		t.Fatal(err)
	}
	if err := r.RecordObservedSession(surface.Session{ID: "sender", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI}); err != nil {
		t.Fatal(err)
	}
	intent, err := r.RecordDeliveryIntent(registry.DeliveryIntentInput{SenderSessionID: "sender", TargetSessionID: from.ID, ProviderKey: "user-envelope", Status: registry.DeliveryIntentSent, Evidence: surface.EvidenceTransportAccepted})
	if err != nil {
		t.Fatal(err)
	}
	fake.observations[from.ID] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "assistant-baseline", InputTurnIDs: []string{"other-envelope"}, Reply: &surface.ReplyResult{Done: true}}
	daemon.observeSession(t.Context(), fake, &from)
	fake.observations[from.ID] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "assistant-completion", InputTurnIDs: []string{"user-envelope"}, Reply: &surface.ReplyResult{Done: true}}
	daemon.observeSession(t.Context(), fake, &from)
	stored, err := r.DeliveryIntent(intent.ID)
	if err != nil || stored.Status != registry.DeliveryIntentDelivered {
		t.Fatalf("intent=%+v err=%v", stored, err)
	}
}

func TestQueuedDeliveryBindsProviderTurnForReconciliation(t *testing.T) {
	daemon, r, fake, from, to := daemonFixture(t)
	_, deliveryID, err := r.QueueDeliveryWithIntent(to.ID, "deliver later", "", surface.SendOptions{SourceSessionID: from.ID})
	if err != nil || deliveryID == 0 {
		t.Fatalf("deliveryID=%d err=%v", deliveryID, err)
	}
	fake.turnID = "turn-queued"
	daemon.drainMessageQueue(t.Context(), fake, &to)
	stored, err := r.DeliveryIntent(deliveryID)
	if err != nil || stored.Status != registry.DeliveryIntentSent || stored.ProviderKey != "turn-queued" {
		t.Fatalf("intent=%+v err=%v", stored, err)
	}
	fake.observations[to.ID] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "turn-before", Reply: &surface.ReplyResult{Done: true}}
	daemon.observeSession(t.Context(), fake, &to)
	if err := r.MarkDeliveryStarted(to.ID, "turn-queued", "turn-before"); err != nil {
		t.Fatal(err)
	}
	fake.observations[to.ID] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "turn-queued", Reply: &surface.ReplyResult{Done: true, Text: "done"}}
	daemon.observeSession(t.Context(), fake, &to)
	stored, err = r.DeliveryIntent(deliveryID)
	if err != nil || stored.Status != registry.DeliveryIntentDelivered {
		t.Fatalf("intent=%+v err=%v", stored, err)
	}
}

func TestQueuedRelayTerminalFailureAsksNobodyAndDoesNotNotifyTheSource(t *testing.T) {
	daemon, r, fake, from, to := daemonFixture(t)
	if _, err := r.AddRoute(from.ID, to.ID, ".*"); err != nil {
		t.Fatal(err)
	}
	daemon.fireRelays(&from, "relay-turn", 0, "forwarded reply")
	fake.sendErr = surface.DeliveryTerminal(errors.New("target rejected input"), surface.DeliveryInvalidRequest)
	daemon.drainMessageQueue(t.Context(), fake, &to)
	daemon.fireRelays(&from, "relay-turn", 0, "forwarded reply")
	if count := r.QueueCount(from.ID); count != 0 {
		t.Fatalf("source notices=%d", count)
	}
	if asks := openDeliveryAsks(t, r); len(asks) != 0 {
		t.Fatalf("a relayed failure raised asks: %+v", asks)
	}
}

func TestQueuedRelaySuccessDoesNotCreateDeliveryProblem(t *testing.T) {
	daemon, r, fake, from, to := daemonFixture(t)
	if _, err := r.AddRoute(from.ID, to.ID, ".*"); err != nil {
		t.Fatal(err)
	}
	daemon.fireRelays(&from, "relay-turn", 0, "forwarded reply")
	daemon.drainMessageQueue(t.Context(), fake, &to)
	if count := r.QueueCount(from.ID); count != 0 {
		t.Fatalf("source notices=%d", count)
	}
	window, err := r.CatalogEventsAfter(0, 10)
	if err != nil || len(withoutQueueCatalogEvents(window.Events)) != 0 {
		t.Fatalf("events=%+v err=%v", window, err)
	}
}

func TestAPhonePushIsTitledWithTheAliasAndNeverNamesItsProjectOrTitle(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	d, r, fake, from, _ := daemonFixture(t)
	root := t.TempDir()
	if _, err := r.AddProject(registry.ProjectRecord{ID: "project-widget", WorkspaceRoot: root, Title: "widget", Added: true, CreatedAt: time.Now()}, ""); err != nil {
		t.Fatal(err)
	}
	from.Name, from.Cwd = "private-project-title", root
	fake.sessions[from.ID] = from
	if err := r.RecordObservedSession(from); err != nil {
		t.Fatal(err)
	}
	if err := r.SetAlias("builder", from.ID); err != nil {
		t.Fatal(err)
	}
	pairing, err := r.CreateDevicePairing("Phone", []string{"read"}, time.Minute)
	if err != nil {
		t.Fatal(err)
	}
	device, _, err := r.CompleteDevicePairing(pairing.Secret, "Phone", "")
	if err != nil {
		t.Fatal(err)
	}
	if err := r.SaveDevicePushTarget(device.ID, "installation", "credential"); err != nil {
		t.Fatal(err)
	}
	received := make(chan map[string]string, 1)
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, request *http.Request) {
		var payload map[string]string
		if err := json.NewDecoder(request.Body).Decode(&payload); err != nil {
			t.Error(err)
		}
		received <- payload
		w.Header().Set("Content-Type", "application/json")
		_, _ = w.Write([]byte(`{"ok":true}`))
	}))
	defer server.Close()
	t.Setenv("AGENTHAIL_PUSH_RELAY_URL", server.URL)
	fake.observations["from"] = &surface.TurnObservation{Status: surface.StatusIdle}
	d.observeSession(t.Context(), fake, &from)
	fake.observations["from"] = &surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "turn-1"}
	d.observeSession(t.Context(), fake, &from)
	fake.observations["from"] = &surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "turn-2", CompletedTurnID: "turn-1", Reply: &surface.ReplyResult{Done: true}}
	d.observeSession(t.Context(), fake, &from)
	select {
	case <-received:
		t.Fatal("active follow-up turn emitted a completion notification")
	case <-time.After(250 * time.Millisecond):
	}
	fake.observations["from"] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "turn-2", Reply: &surface.ReplyResult{Done: true}}
	d.observeSession(t.Context(), fake, &from)
	select {
	case payload := <-received:
		if payload["title"] != "@builder" || payload["message"] != "Finished" || strings.Contains(payload["title"]+payload["message"], "private-project-title") || strings.Contains(payload["title"]+payload["message"], "widget") {
			t.Fatalf("payload=%+v", payload)
		}
		if payload["sessionId"] != from.ID {
			t.Fatalf("sessionId=%q want=%q", payload["sessionId"], from.ID)
		}
		if payload["turnId"] != "turn-2" {
			t.Fatalf("turnId=%q", payload["turnId"])
		}
	case <-time.After(3 * time.Second):
		t.Fatal("mobile completion notification was not sent")
	}
}

func TestCompletionNotificationDoesNotSendForBusyBaseline(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	d, r, fake, from, _ := daemonFixture(t)
	pairing, err := r.CreateDevicePairing("Phone", []string{"read"}, time.Minute)
	if err != nil {
		t.Fatal(err)
	}
	device, _, err := r.CompleteDevicePairing(pairing.Secret, "Phone", "")
	if err != nil {
		t.Fatal(err)
	}
	if err := r.SaveDevicePushTarget(device.ID, "installation", "credential"); err != nil {
		t.Fatal(err)
	}
	received := make(chan struct{}, 1)
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, request *http.Request) {
		received <- struct{}{}
		w.Header().Set("Content-Type", "application/json")
		_, _ = w.Write([]byte(`{"ok":true}`))
	}))
	defer server.Close()
	t.Setenv("AGENTHAIL_PUSH_RELAY_URL", server.URL)
	fake.observations["from"] = &surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "old-turn"}
	d.observeSession(t.Context(), fake, &from)
	fake.observations["from"] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "old-completion", Reply: &surface.ReplyResult{Done: true}}
	d.observeSession(t.Context(), fake, &from)
	select {
	case <-received:
		t.Fatal("busy baseline emitted a completion notification")
	case <-time.After(250 * time.Millisecond):
	}
}

func TestCompletionNotificationWaitsForBackgroundWork(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	d, r, fake, from, _ := daemonFixture(t)
	pairing, err := r.CreateDevicePairing("Phone", []string{"read"}, time.Minute)
	if err != nil {
		t.Fatal(err)
	}
	device, _, err := r.CompleteDevicePairing(pairing.Secret, "Phone", "")
	if err != nil {
		t.Fatal(err)
	}
	if err := r.SaveDevicePushTarget(device.ID, "installation", "credential"); err != nil {
		t.Fatal(err)
	}
	received := make(chan map[string]string, 2)
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, request *http.Request) {
		var payload map[string]string
		if err := json.NewDecoder(request.Body).Decode(&payload); err != nil {
			t.Error(err)
		}
		received <- payload
		w.Header().Set("Content-Type", "application/json")
		_, _ = w.Write([]byte(`{"ok":true}`))
	}))
	defer server.Close()
	t.Setenv("AGENTHAIL_PUSH_RELAY_URL", server.URL)
	running := &surface.BackgroundTasks{Running: true, Source: surface.BackgroundSourceHost, Tasks: []surface.BackgroundTask{{ID: "b1", Kind: surface.BackgroundShell, Description: "build"}}}
	fake.observations["from"] = &surface.TurnObservation{Status: surface.StatusIdle}
	d.observeSession(t.Context(), fake, &from)
	fake.observations["from"] = &surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "turn-1"}
	d.observeSession(t.Context(), fake, &from)
	fake.observations["from"] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "turn-1", Reply: &surface.ReplyResult{Done: true}, BackgroundTasks: running}
	d.observeSession(t.Context(), fake, &from)
	if !surface.BackgroundRunning(from.BackgroundTasks) {
		t.Fatalf("session background=%+v", from.BackgroundTasks)
	}
	select {
	case payload := <-received:
		t.Fatalf("a turn that left a background shell running notified: %+v", payload)
	case <-time.After(250 * time.Millisecond):
	}
	// The follow-up turn Claude starts when the shell reports is not seen
	// busy; the arm the first turn left still fires for it.
	fake.observations["from"] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "turn-2", Reply: &surface.ReplyResult{Done: true}}
	d.observeSession(t.Context(), fake, &from)
	select {
	case payload := <-received:
		if payload["turnId"] != "turn-2" {
			t.Fatalf("payload=%+v", payload)
		}
	case <-time.After(3 * time.Second):
		t.Fatal("the follow-up turn that ended the background work did not notify")
	}
	if from.BackgroundTasks != nil {
		t.Fatalf("session background=%+v", from.BackgroundTasks)
	}
}

func TestRelayBoundsVerboseCompletionText(t *testing.T) {
	daemon, r, fake, from, _ := daemonFixture(t)
	if _, err := r.AddRoute("from", "to", ".*"); err != nil {
		t.Fatal(err)
	}
	text := strings.Repeat("x", maxRelayText+1000)
	fake.observations["from"] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "baseline", Reply: &surface.ReplyResult{Text: "old", Done: true}}
	daemon.observeSession(t.Context(), fake, &from)
	fake.accepted = false
	fake.observations["from"] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "verbose", Reply: &surface.ReplyResult{Text: text, Done: true}}
	daemon.observeSession(t.Context(), fake, &from)
	items, err := r.ListQueue(false, nil)
	if err != nil || len(items) != 1 {
		t.Fatalf("items=%+v err=%v", items, err)
	}
	if len(items[0].Message) > maxRelayText+200 || !strings.Contains(items[0].Message, "relay text truncated") {
		t.Fatalf("relay payload length=%d", len(items[0].Message))
	}
}

func TestRelayQueuesDurablyForClosedClaudeSession(t *testing.T) {
	d, r, _, from, _ := daemonFixture(t)
	closed := surface.Session{ID: "closed", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Status: surface.StatusIdle, PID: 2147483647}
	if err := r.RecordObservedSession(closed); err != nil {
		t.Fatal(err)
	}
	if _, err := r.AddRoute(from.ID, closed.ID, ".*"); err != nil {
		t.Fatal(err)
	}
	d.fireRelays(&from, "done", 0, "finished")
	if count := r.QueueCount(closed.ID); count != 1 {
		t.Fatalf("closed target queued=%d", count)
	}
	history, err := r.ListHistory(10, closed.ID)
	if err != nil || len(history) == 0 || history[0].Kind != "relay" {
		t.Fatalf("history=%+v err=%v", history, err)
	}
}

func TestClaudeRoutePruneRemovesOnlyInactiveRoutesFromAnExitedSource(t *testing.T) {
	d, r, _, from, to := daemonFixture(t)
	closed := surface.Session{ID: "closed", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Status: surface.StatusIdle, PID: 2147483647, Transcript: "/tmp/closed.jsonl"}
	if err := r.RecordObservedSession(closed); err != nil {
		t.Fatal(err)
	}
	active, err := r.AddRoute(closed.ID, to.ID, ".*")
	if err != nil {
		t.Fatal(err)
	}
	spent, err := r.AddRoute(closed.ID, to.ID, "spent")
	if err != nil {
		t.Fatal(err)
	}
	if err := r.DeactivateRoute(spent); err != nil {
		t.Fatal(err)
	}
	inbound, err := r.AddRoute(from.ID, closed.ID, ".*")
	if err != nil {
		t.Fatal(err)
	}
	d.Surfaces = append(d.Surfaces, &daemonSurface{kind: surface.KindClaude, sessions: map[string]surface.Session{}})
	_, _ = d.refreshAndPruneInactiveClaudeRoutes(context.Background(), time.Now().Add(time.Hour), true)
	routes, err := r.ListRoutes()
	if err != nil || len(routes) != 2 || routes[0].ID != active || routes[1].ID != inbound {
		t.Fatalf("routes=%+v err=%v", routes, err)
	}
}

func TestRelayStopsAtHopLimit(t *testing.T) {
	daemon, r, fake, _, _ := daemonFixture(t)
	for index := 0; index <= maxRelayHops+1; index++ {
		id := fmt.Sprintf("hop-%d", index)
		session := surface.Session{ID: id, Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusIdle, Source: "vscode", Transport: "desktop"}
		if err := r.RecordObservedSession(session); err != nil {
			t.Fatal(err)
		}
		fake.sessions[id] = session
	}
	for index := 0; index <= maxRelayHops; index++ {
		if _, err := r.AddRoute(fmt.Sprintf("hop-%d", index), fmt.Sprintf("hop-%d", index+1), ".*"); err != nil {
			t.Fatal(err)
		}
	}
	fake.observations["hop-0"] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "baseline-0", Reply: &surface.ReplyResult{Text: "baseline", Done: true}}
	daemon.observeSession(t.Context(), fake, sessionPointer(fake.sessions["hop-0"]))
	fake.observations["hop-0"] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "done-0", Reply: &surface.ReplyResult{Text: "Done", Done: true}}
	daemon.observeSession(t.Context(), fake, sessionPointer(fake.sessions["hop-0"]))
	for index := 1; index <= maxRelayHops; index++ {
		id := fmt.Sprintf("hop-%d", index)
		item, err := r.QueueItem(int64(index), nil)
		if err != nil {
			t.Fatal(err)
		}
		fake.observations[id] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "baseline-" + id, Reply: &surface.ReplyResult{Text: "baseline", Done: true}}
		daemon.observeSession(t.Context(), fake, sessionPointer(fake.sessions[id]))
		fake.observations[id] = &surface.TurnObservation{Status: surface.StatusIdle, InputTurnIDs: []string{"input-" + id}, CompletedTurnID: "done-" + id, Reply: &surface.ReplyResult{Text: "Done", UserText: item.Message, Done: true}}
		daemon.observeSession(t.Context(), fake, sessionPointer(fake.sessions[id]))
	}
	if r.QueueCount(fmt.Sprintf("hop-%d", maxRelayHops)) != 0 {
		t.Fatal("relay exceeded hop limit")
	}
	if r.QueueCount(fmt.Sprintf("hop-%d", maxRelayHops+1)) != 0 {
		t.Fatal("handoff crossed hop limit")
	}
	routes, err := r.ListRoutes()
	if err != nil || routes[len(routes)-1].PendingCount != 0 || routes[len(routes)-1].FireCount != 0 {
		t.Fatalf("route=%+v err=%v", routes, err)
	}
}

func sessionPointer(session surface.Session) *surface.Session { return &session }

func TestRelayHoldsReadOnlyCodexTerminalDestination(t *testing.T) {
	daemon, r, _, from, to := daemonFixture(t)
	to.Source = "cli"
	to.Transport = "readOnly"
	if err := r.RecordObservedSession(to); err != nil {
		t.Fatal(err)
	}
	if _, err := r.AddRoute(from.ID, to.ID, ".*"); err != nil {
		t.Fatal(err)
	}
	daemon.fireRelays(&from, "completion", 0, "handoff")
	if r.QueueCount(to.ID) != 0 {
		t.Fatal("read-only relay destination was queued")
	}
	routes, err := r.ListRoutes()
	if err != nil || routes[0].PendingCount != 1 || routes[0].EventCursor != 0 || !strings.Contains(routes[0].LastError, "read-only") {
		t.Fatalf("routes=%+v err=%v", routes, err)
	}
}

func TestScanDoesNotStartSurfaceRuntime(t *testing.T) {
	daemon, _, fake, _, _ := daemonFixture(t)
	runtimeSurface := &runtimeDaemonSurface{daemonSurface: fake}
	daemon.Surfaces = []surface.Surface{runtimeSurface}
	daemon.scanAndRelay(t.Context())
	if runtimeSurface.ensureCalls.Load() != 0 {
		t.Fatalf("ensure calls=%d", runtimeSurface.ensureCalls.Load())
	}
}

func TestScanDrainsClaudeQueueWithObservedIdleStatus(t *testing.T) {
	daemon, r, fake, _, to := daemonFixture(t)
	to.Status = surface.StatusBusy
	if err := r.RecordObservedSession(to); err != nil {
		t.Fatal(err)
	}
	if err := r.QueueMessage(to.ID, "deliver after idle"); err != nil {
		t.Fatal(err)
	}
	fake.rejectBusy = true
	fake.observations[to.ID] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "done"}

	daemon.scanAndRelay(t.Context())

	if r.QueueCount(to.ID) != 0 || len(fake.sent) != 1 || fake.sent[0] != "deliver after idle" {
		t.Fatalf("pending=%d sent=%v", r.QueueCount(to.ID), fake.sent)
	}
}

func TestScanRefreshesClaudeMetadataWithoutRoutesBeforeQueueDrain(t *testing.T) {
	d, r, _, _, _ := daemonFixture(t)
	oldLastActive := time.Now().Add(-time.Hour)
	liveLastActive := time.Now().Truncate(time.Millisecond)
	stale := surface.Session{ID: "claude-queued", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Status: surface.StatusIdle, LastActive: oldLastActive}
	live := stale
	live.Status = surface.StatusBusy
	live.LastActive = liveLastActive
	if err := r.RecordObservedSession(stale); err != nil {
		t.Fatal(err)
	}
	if err := r.QueueMessage(stale.ID, "wait for completion"); err != nil {
		t.Fatal(err)
	}
	base := &daemonSurface{kind: surface.KindClaude, sessions: map[string]surface.Session{live.ID: live}, accepted: true}
	claude := &refreshAwareClaudeSurface{daemonSurface: base, liveLastActive: liveLastActive}
	d.Surfaces = []surface.Surface{claude}

	d.scanAndRelay(t.Context())

	registered, err := r.Session(stale.ID)
	if err != nil {
		t.Fatal(err)
	}
	if registered.Status != surface.StatusBusy || !registered.LastActive.Equal(liveLastActive) {
		t.Fatalf("registered=%+v", registered)
	}
	if r.QueueCount(stale.ID) != 1 || len(base.sent) != 0 {
		t.Fatalf("pending=%d sent=%v", r.QueueCount(stale.ID), base.sent)
	}
}

func TestScanDoesNotDrainClaudeQueueWhenMetadataRefreshFails(t *testing.T) {
	d, r, _, _, _ := daemonFixture(t)
	session := surface.Session{ID: "claude-stale", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Status: surface.StatusIdle, LastActive: time.Now().Add(-time.Hour)}
	if err := r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	if err := r.QueueMessage(session.ID, "wait for a safe refresh"); err != nil {
		t.Fatal(err)
	}
	base := &daemonSurface{kind: surface.KindClaude, sessions: map[string]surface.Session{session.ID: session}, observations: map[string]*surface.TurnObservation{session.ID: {Status: surface.StatusIdle}}, accepted: true}
	d.Surfaces = []surface.Surface{&failingClaudeListSurface{daemonSurface: base}}

	d.scanAndRelay(t.Context())

	if r.QueueCount(session.ID) != 1 || len(base.sent) != 0 {
		t.Fatalf("pending=%d sent=%v", r.QueueCount(session.ID), base.sent)
	}
}

func TestQueuedCompactBlocksFollowingMessageUntilCompletion(t *testing.T) {
	daemon, r, fake, _, to := daemonFixture(t)
	release := make(chan struct{})
	fake.compactRelease = release
	if _, err := r.QueueCompact(to.ID); err != nil {
		t.Fatal(err)
	}
	if err := r.QueueMessage(to.ID, "follow-up"); err != nil {
		t.Fatal(err)
	}
	fake.observations[to.ID] = &surface.TurnObservation{Status: surface.StatusIdle}

	daemon.scanAndRelay(t.Context())
	deadline := time.Now().Add(time.Second)
	for fake.compactCalls.Load() != 1 && time.Now().Before(deadline) {
		time.Sleep(time.Millisecond)
	}
	if len(fake.sent) != 0 || r.QueueCount(to.ID) != 2 || fake.compactCalls.Load() != 1 {
		t.Fatalf("while compacting sent=%v pending=%d compact=%d", fake.sent, r.QueueCount(to.ID), fake.compactCalls.Load())
	}

	close(release)
	deadline = time.Now().Add(time.Second)
	for r.QueueCount(to.ID) != 1 && time.Now().Before(deadline) {
		time.Sleep(time.Millisecond)
	}
	daemon.scanAndRelay(t.Context())
	if len(fake.sent) != 1 || fake.sent[0] != "follow-up" || r.QueueCount(to.ID) != 0 {
		t.Fatalf("after completion sent=%v pending=%d", fake.sent, r.QueueCount(to.ID))
	}
}

func TestQueuedCompactUnknownOutcomeIsNotRetried(t *testing.T) {
	daemon, r, fake, _, to := daemonFixture(t)
	fake.compactErr = surface.DeliveryOutcomeUnknown(errors.New("confirmation lost"))
	id, err := r.QueueCompact(to.ID)
	if err != nil {
		t.Fatal(err)
	}
	fake.observations[to.ID] = &surface.TurnObservation{Status: surface.StatusIdle}
	daemon.scanAndRelay(t.Context())
	deadline := time.Now().Add(time.Second)
	var item *registry.QueueRow
	for time.Now().Before(deadline) {
		item, err = r.QueueItem(id, nil)
		if err == nil && item.Status == "dead" {
			break
		}
		time.Sleep(time.Millisecond)
	}
	if err != nil || item == nil || item.Status != "dead" || item.Evidence != surface.EvidenceUnknown {
		t.Fatalf("item=%+v err=%v", item, err)
	}
	daemon.scanAndRelay(t.Context())
	if fake.compactCalls.Load() != 1 {
		t.Fatalf("compact calls=%d", fake.compactCalls.Load())
	}
}

func TestQueuedClaudeCompactIsDeliveredOnlyAfterTranscriptBoundary(t *testing.T) {
	daemon, r, _, _, _ := daemonFixture(t)
	path := filepath.Join(t.TempDir(), "transcript.jsonl")
	if err := os.WriteFile(path, []byte(`{"type":"user","message":{"content":"ready"}}`+"\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	fixture := claudetest.New(t)
	fixture.Record("conversation-compact", fixture.Home, "session_compact")
	session := surface.Session{ID: "conversation-compact", Bridge: "session_compact", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, PID: fixture.PID, Status: surface.StatusIdle, Transcript: path}
	if err := r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	id, err := r.QueueCompact(session.ID)
	if err != nil {
		t.Fatal(err)
	}
	requestSent := make(chan string, 1)
	claude := claudesurface.NewClaudeWithRequest(signin.Fixed{Browser: signin.Chrome}, fixture.Home, func(_ context.Context, method, url string, _ map[string]string, body string, _ browsercookie.Source, _ time.Duration) (int, string, error) {
		if method == "GET" && strings.HasSuffix(url, "/v1/code/sessions/cse_compact") {
			return 200, `{"response_shape":{"id":"cse_compact","connection_status":"connected"}}`, nil
		}
		if method != "POST" || !strings.Contains(url, "/v1/code/sessions/") {
			t.Fatalf("method=%s url=%s", method, url)
		}
		requestSent <- body
		return 200, `{}`, nil
	})

	daemon.drainMessageQueue(t.Context(), claude, &session)
	var requestUUID string
	select {
	case body := <-requestSent:
		if !strings.Contains(body, `"content":"/compact"`) {
			t.Fatalf("body=%s", body)
		}
		var envelope struct {
			Events []struct {
				Payload struct {
					UUID string `json:"uuid"`
				} `json:"payload"`
			} `json:"events"`
		}
		if err := json.Unmarshal([]byte(body), &envelope); err != nil || len(envelope.Events) != 1 {
			t.Fatalf("body=%s err=%v", body, err)
		}
		requestUUID = envelope.Events[0].Payload.UUID
	case <-time.After(time.Second):
		t.Fatal("compact command was not sent")
	}
	item, err := r.QueueItem(id, nil)
	if err != nil || item.Status != "inflight" || item.Evidence == surface.EvidenceDelivered {
		t.Fatalf("before boundary item=%+v err=%v", item, err)
	}

	f, err := os.OpenFile(path, os.O_APPEND|os.O_WRONLY, 0)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := fmt.Fprintf(f, "{\"type\":\"user\",\"uuid\":%q,\"message\":{\"content\":\"/compact\"}}\n{\"type\":\"system\",\"subtype\":\"compact_boundary\",\"content\":\"done\"}\n", requestUUID); err != nil {
		f.Close()
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
	deadline := time.Now().Add(time.Second)
	for time.Now().Before(deadline) {
		item, err = r.QueueItem(id, nil)
		if err == nil && item.Status == "delivered" {
			break
		}
		time.Sleep(time.Millisecond)
	}
	if err != nil || item.Status != "delivered" || item.Evidence != surface.EvidenceDelivered {
		t.Fatalf("after boundary item=%+v err=%v", item, err)
	}
}

func TestFailedCompletionIsNotRelayed(t *testing.T) {
	daemon, r, fake, from, _ := daemonFixture(t)
	if _, err := r.AddRoute("from", "to", ".*"); err != nil {
		t.Fatal(err)
	}
	fake.observations["from"] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "baseline", Reply: &surface.ReplyResult{Text: "ok", Done: true}}
	daemon.observeSession(t.Context(), fake, &from)
	fake.observations["from"] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "failed", Reply: &surface.ReplyResult{Text: "partial", Done: true, Error: "turn failed"}}
	daemon.observeSession(t.Context(), fake, &from)
	if r.QueueCount("to") != 0 || len(fake.sent) != 0 {
		t.Fatalf("failed completion relayed: pending=%d sent=%v", r.QueueCount("to"), fake.sent)
	}
}

func TestRelayIsPersistedWhileDestinationIsUnavailable(t *testing.T) {
	daemon, r, fake, from, to := daemonFixture(t)
	if _, err := r.AddRoute("from", "to", ".*"); err != nil {
		t.Fatal(err)
	}
	fake.observations["from"] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "baseline", Reply: &surface.ReplyResult{Text: "old", Done: true}}
	daemon.observeSession(t.Context(), fake, &from)
	delete(fake.sessions, "to")
	fake.observations["from"] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "next", Reply: &surface.ReplyResult{Text: "handoff", Done: true}}
	daemon.observeSession(t.Context(), fake, &from)
	if r.QueueCount("to") != 1 {
		t.Fatalf("relay was not durably queued: pending=%d", r.QueueCount("to"))
	}
	fake.sessions["to"] = to
	fake.accepted = true
	daemon.drainMessageQueue(t.Context(), fake, &to)
	if r.QueueCount("to") != 0 || len(fake.sent) != 1 {
		t.Fatalf("pending=%d sent=%v", r.QueueCount("to"), fake.sent)
	}
}

func TestRelayToUnavailableSurfaceRemainsQueuedWithoutNotifyingSource(t *testing.T) {
	d, r, _, from, to := daemonFixture(t)
	if err := r.RecordObservedSession(surface.Session{ID: to.ID, Surface: surface.KindNotion, RuntimeKind: surface.RuntimeNotionWeb, Status: surface.StatusIdle}); err != nil {
		t.Fatal(err)
	}
	if _, err := r.AddRoute(from.ID, to.ID, ".*"); err != nil {
		t.Fatal(err)
	}
	d.fireRelays(&from, "reply-turn", 0, "reply body")
	d.fireRelays(&from, "reply-turn", 0, "reply body")
	if r.QueueCount(from.ID) != 0 || r.QueueCount(to.ID) != 1 {
		t.Fatal("relay must queue once without notifying source")
	}
}

func TestQueuedSendRecordsTheModelNoticeItsTurnReported(t *testing.T) {
	d, r, fake, _, to := daemonFixture(t)
	fake.notice = "Dropped the pending model gpt-sol: the thread moved from gpt-luna to gpt-terra after it was chosen, so this turn runs on gpt-terra."
	if err := r.QueueMessage(to.ID, "queued after a model change"); err != nil {
		t.Fatal(err)
	}
	d.drainMessageQueue(context.Background(), fake, &to)
	history, err := r.ListHistory(20, to.ID)
	if err != nil {
		t.Fatal(err)
	}
	for _, entry := range history {
		if entry.Kind == "model" && entry.Message == fake.notice {
			return
		}
	}
	t.Fatalf("no model notice in history: %+v", history)
}
