package daemon

import (
	"bufio"
	"bytes"
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"reflect"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/dashconfig"
	"github.com/zm2231/agenthail/internal/delivery"
	registrypkg "github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/codexsurface"
)

const dashboardTestToken = "secret"

// signedInHandler is a dashboard with a browser already signed in to it, as
// after redeeming a login link.
type signedInHandler struct {
	http.Handler
	cookie *http.Cookie
}

func dashboardRouter(d *Daemon) http.Handler {
	cookie, err := signInBrowser(d.Registry)
	if err != nil {
		panic(err)
	}
	return signedInHandler{Handler: d.dashboardHandler(&dashboardServer{token: dashboardTestToken}), cookie: cookie}
}

func addBrowserCookie(handler http.Handler, request *http.Request) {
	if signed, ok := handler.(signedInHandler); ok {
		request.AddCookie(signed.cookie)
	}
}

func serveDashboardRequest(handler http.Handler, method, target, body string) *httptest.ResponseRecorder {
	request := httptest.NewRequest(method, target, strings.NewReader(body))
	request.Host = "example.test"
	request.Header.Set("Origin", "http://example.test")
	addBrowserCookie(handler, request)
	response := httptest.NewRecorder()
	handler.ServeHTTP(response, request)
	return response
}

func readDashboardState(t *testing.T, handler http.Handler) dashboardState {
	t.Helper()
	response := serveDashboardRequest(handler, http.MethodGet, "/api/state?fresh=1", "")
	if response.Code != http.StatusOK {
		t.Fatalf("state status=%d body=%s", response.Code, response.Body.String())
	}
	var state dashboardState
	if err := json.Unmarshal(response.Body.Bytes(), &state); err != nil {
		t.Fatal(err)
	}
	return state
}

type dashboardClaudeRunSurface struct {
	*daemonSurface
	runs         []surface.ClaudeRunObservation
	runsErr      error
	blockRuns    bool
	processStart time.Time
	links        []surface.ClaudeSubagentLink
	linkParents  []string
}

func (s *dashboardClaudeRunSurface) ObserveClaudeRuns(context.Context) ([]surface.ClaudeRunObservation, error) {
	return s.runs, nil
}

func (s *dashboardClaudeRunSurface) ObserveSessionClaudeRuns(ctx context.Context, session *surface.Session) ([]surface.ClaudeRunObservation, error) {
	if s.blockRuns {
		<-ctx.Done()
		return nil, ctx.Err()
	}
	if s.runsErr != nil {
		return nil, s.runsErr
	}
	return surface.CurrentClaudeRuns(s.runs, session.ID, s.processStart), nil
}

func (s *dashboardClaudeRunSurface) ObserveClaudeSubagents(_ context.Context, session *surface.Session) ([]surface.ClaudeSubagentLink, error) {
	s.linkParents = append(s.linkParents, session.ID+" "+session.Transcript)
	var links []surface.ClaudeSubagentLink
	for _, link := range s.links {
		if link.ParentSessionID == session.ID {
			links = append(links, link)
		}
	}
	return links, nil
}

func (s *dashboardClaudeRunSurface) ObserveAllClaudeSubagents(context.Context) ([]surface.ClaudeSubagentLink, error) {
	return s.links, nil
}

var _ surface.ClaudeRunObserver = (*dashboardClaudeRunSurface)(nil)

type sessionPageReadProbe struct {
	*daemonSurface
	contextCalls atomic.Int32
	modelCalls   atomic.Int32
	modelsCalls  atomic.Int32
	readCalls    atomic.Int32
	release      chan struct{}
}

type goalControlSurface struct {
	*daemonSurface
	updates []surface.GoalUpdate
}

func (s *goalControlSurface) UpdateGoal(_ context.Context, _ *surface.Session, update surface.GoalUpdate) error {
	s.updates = append(s.updates, update)
	return nil
}

func TestDashboardGoalActionsUseTypedUpdatesAndValidateBudget(t *testing.T) {
	_, registry, fake, from, _ := daemonFixture(t)
	fake.caps.Goal, fake.caps.GoalSet, fake.caps.GoalStatus = true, true, true
	adapter := &goalControlSurface{daemonSurface: fake}
	handler := dashboardRouter(newTestDaemon(t, registry, []surface.Surface{adapter}))
	request := func(action, message string) *httptest.ResponseRecorder {
		body, _ := json.Marshal(map[string]string{"action": action, "sessionId": from.ID, "message": message})
		return serveDashboardRequest(handler, http.MethodPost, "/api/action", string(body))
	}
	if response := request("goal-edit", "keep paused"); response.Code != http.StatusOK {
		t.Fatalf("goal-edit status=%d body=%s", response.Code, response.Body.String())
	}
	if len(adapter.updates) != 1 || adapter.updates[0].Objective == nil || *adapter.updates[0].Objective != "keep paused" || adapter.updates[0].Status != nil {
		t.Fatalf("goal-edit update=%+v", adapter.updates)
	}
	if response := request("goal-budget", ""); response.Code != http.StatusOK || !adapter.updates[1].ClearTokenBudget {
		t.Fatalf("blank budget status=%d updates=%+v", response.Code, adapter.updates)
	}
	if response := request("goal-budget", "-1"); response.Code != http.StatusBadRequest {
		t.Fatalf("negative budget status=%d body=%s", response.Code, response.Body.String())
	}
}

func (p *sessionPageReadProbe) ContextUsage(context.Context, *surface.Session) (*surface.ContextUsage, error) {
	p.contextCalls.Add(1)
	return &surface.ContextUsage{UsedTokens: 150000, ContextWindow: 200000, CompactionCount: 2}, nil
}

func (p *sessionPageReadProbe) Model(context.Context, *surface.Session, string) (string, error) {
	p.modelCalls.Add(1)
	return "should-not-be-read", nil
}

func (p *sessionPageReadProbe) Models(context.Context) ([]surface.ModelOption, error) {
	p.modelsCalls.Add(1)
	return []surface.ModelOption{{ID: "should-not-be-read"}}, nil
}

func (p *sessionPageReadProbe) ReadSession(ctx context.Context, _ *surface.Session, _ surface.SessionReadRequest) (*surface.SessionReadResult, error) {
	p.readCalls.Add(1)
	select {
	case <-p.release:
		return &surface.SessionReadResult{Items: []surface.TimelineItem{}}, nil
	case <-ctx.Done():
		return nil, ctx.Err()
	}
}

func TestDashboardSessionReadsJournalWithoutProviderMetadata(t *testing.T) {
	_, registry, fake, from, _ := daemonFixture(t)
	if _, _, err := registry.AppendSessionJournalEntry(registrypkg.SessionJournalEntry{SessionID: from.ID, Kind: "text", ProviderKey: "warm-item", Payload: []byte(`{"itemId":"warm-item","version":1,"op":"upsert","kind":"text","role":"assistant","body":"journal"}`)}, registrypkg.SessionJournalRetention{Count: 8, Bytes: 4096}); err != nil {
		t.Fatal(err)
	}
	probe := &sessionPageReadProbe{daemonSurface: fake, release: make(chan struct{})}
	probe.caps.Model = true
	d := newTestDaemon(t, registry, []surface.Surface{probe})
	defer d.sources.shutdown()
	defer close(probe.release)
	handler := dashboardRouter(d)
	const viewers = 5
	var wait sync.WaitGroup
	responses := make([]*httptest.ResponseRecorder, viewers)
	started := time.Now()
	for index := range viewers {
		wait.Add(1)
		go func() {
			defer wait.Done()
			responses[index] = serveDashboardRequest(handler, http.MethodGet, "/api/session?id=from&timeline=1", "")
		}()
	}
	wait.Wait()
	if elapsed := time.Since(started); elapsed > 3*time.Second {
		t.Fatalf("blocked provider delayed warm journal pages past the catch-up bound: %s", elapsed)
	}
	for _, response := range responses {
		if response.Code != http.StatusOK {
			t.Fatalf("status=%d body=%s", response.Code, response.Body.String())
		}
		var body struct {
			Timeline surface.SessionTimeline `json:"timeline"`
		}
		if err := json.Unmarshal(response.Body.Bytes(), &body); err != nil {
			t.Fatal(err)
		}
		if body.Timeline.Source != "journal" || len(body.Timeline.Items) != 1 || body.Timeline.Items[0].Text != "journal" {
			t.Fatalf("timeline=%+v", body.Timeline)
		}
	}
	time.Sleep(50 * time.Millisecond)
	if got := probe.contextCalls.Load() + probe.modelCalls.Load() + probe.modelsCalls.Load(); got != 0 {
		t.Fatalf("metadata reads=%d (context=%d model=%d models=%d)", got, probe.contextCalls.Load(), probe.modelCalls.Load(), probe.modelsCalls.Load())
	}
	if got := probe.readCalls.Load(); got > 1 {
		t.Fatalf("background session reads=%d for %d viewers, want one shared source", got, viewers)
	}
}

func TestDashboardSessionMetadataExposesValidatedClaudeRunObservations(t *testing.T) {
	_, registry, _, from, _ := daemonFixture(t)
	from.Surface = surface.KindClaude
	from.RuntimeKind = surface.RuntimeClaudeCLI
	from.ID = "claude-session"
	from.Transcript = "/projects/encoded-cwd/transcript-1.jsonl"
	if err := registry.RecordObservedSession(from); err != nil {
		t.Fatal(err)
	}
	fake := &dashboardClaudeRunSurface{
		daemonSurface: &daemonSurface{kind: surface.KindClaude, sessions: map[string]surface.Session{from.ID: from}, accepted: true},
		runs:          []surface.ClaudeRunObservation{{JobID: "job-1", SessionID: from.ID, RunType: "bg", ProviderState: "working"}, {JobID: "other", SessionID: "other", RunType: "bg"}},
		links:         []surface.ClaudeSubagentLink{{ParentSessionID: from.ID, AgentID: "agent-1", TranscriptPath: "/tmp/agent-1.jsonl"}, {ParentSessionID: "other", AgentID: "agent-2"}},
	}
	response := serveDashboardRequest(dashboardRouter(newTestDaemon(t, registry, []surface.Surface{fake})), http.MethodGet, "/api/session-metadata?id="+from.ID, "")
	if response.Code != http.StatusOK {
		t.Fatalf("status=%d body=%s", response.Code, response.Body.String())
	}
	var body struct {
		Runs  []surface.ClaudeRunObservation `json:"claudeRuns"`
		Links []surface.ClaudeSubagentLink   `json:"claudeSubagents"`
	}
	if err := json.Unmarshal(response.Body.Bytes(), &body); err != nil {
		t.Fatal(err)
	}
	if len(body.Runs) != 1 || body.Runs[0].JobID != "job-1" || len(body.Links) != 1 || body.Links[0].AgentID != "agent-1" {
		t.Fatalf("body=%+v", body)
	}
	if want := []string{from.ID + " " + from.Transcript}; !reflect.DeepEqual(fake.linkParents, want) {
		t.Fatalf("subagent reads=%q, want only %q", fake.linkParents, want)
	}
}

func TestDashboardSessionResolvesExactAlias(t *testing.T) {
	d, registry, _, _, _ := daemonFixture(t)
	if err := registry.SetAlias("reviewer", "from"); err != nil {
		t.Fatal(err)
	}
	for _, reference := range []string{"reviewer", "@reviewer"} {
		response := httptest.NewRecorder()
		d.dashboardSessionHandler(response, httptest.NewRequest(http.MethodGet, "/api/session?id="+url.QueryEscape(reference), nil))
		if response.Code != http.StatusOK {
			t.Fatalf("%s: status=%d body=%s", reference, response.Code, response.Body.String())
		}
		var body struct {
			Session struct {
				ID string `json:"id"`
			} `json:"session"`
		}
		if err := json.Unmarshal(response.Body.Bytes(), &body); err != nil {
			t.Fatal(err)
		}
		if body.Session.ID != "from" {
			t.Fatalf("%s: resolved %q", reference, body.Session.ID)
		}
	}
	for _, reference := range []string{"revi", "@Reviewer"} {
		response := httptest.NewRecorder()
		d.dashboardSessionHandler(response, httptest.NewRequest(http.MethodGet, "/api/session?id="+url.QueryEscape(reference), nil))
		if response.Code != http.StatusNotFound {
			t.Fatalf("%s: status=%d", reference, response.Code)
		}
	}
}

func TestDashboardSessionReadDoesNotNegotiateWritableAccess(t *testing.T) {
	_, registry, fake, _, _ := daemonFixture(t)
	session := surface.Session{ID: "history", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusIdle, Source: "cli", Transport: "readOnly"}
	if err := registry.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	adapter := &accessDaemonSurface{daemonSurface: fake}
	response := serveDashboardRequest(dashboardRouter(newTestDaemon(t, registry, []surface.Surface{adapter})), http.MethodGet, "/api/session?id=history", "")
	if response.Code != http.StatusOK {
		t.Fatalf("status=%d body=%s", response.Code, response.Body.String())
	}
	if adapter.ensureCalls.Load() != 0 {
		t.Fatalf("writable access checks=%d", adapter.ensureCalls.Load())
	}
	stored, err := registry.Session(session.ID)
	if err != nil {
		t.Fatal(err)
	}
	if stored.Transport != "readOnly" {
		t.Fatalf("transport=%q", stored.Transport)
	}
}

func TestSessionTranscriptIsBoundedWithoutDroppingAnExchange(t *testing.T) {
	exchanges := make([]surface.Exchange, 50)
	for index := range exchanges {
		exchanges[index] = surface.Exchange{User: strings.Repeat("\x01", 1<<20), Assistant: strings.Repeat("answer", 1<<18), Timestamp: time.Unix(int64(index), 0)}
	}
	exchanges[0] = surface.Exchange{User: "short", Assistant: "reply", Timestamp: time.Unix(0, 0)}
	bounded, metadata := truncateSessionExchanges(exchanges)
	if !metadata.Truncated || len(bounded) != len(exchanges) || bounded[0].User != "short" || bounded[0].Assistant != "reply" {
		t.Fatalf("metadata=%+v exchanges=%d", metadata, len(bounded))
	}
	body, err := json.Marshal(map[string]any{"exchanges": bounded})
	if err != nil {
		t.Fatal(err)
	}
	if len(body) > sessionTranscriptJSONBudget+(32<<10) {
		t.Fatalf("encoded transcript response is %d bytes", len(body))
	}
	for index, exchange := range bounded {
		if exchange.Timestamp != exchanges[index].Timestamp || exchange.User == "" || exchange.Assistant == "" {
			t.Fatalf("exchange %d lost its prompt, reply or time: %+v", index, exchange.Timestamp)
		}
	}
}

func TestDashboardRequiresTokenAndRejectsCrossOriginActions(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	d, _, _, _, _ := daemonFixture(t)
	handler := d.dashboardHandler(&dashboardServer{token: dashboardTestToken})
	unauthorized := httptest.NewRecorder()
	handler.ServeHTTP(unauthorized, httptest.NewRequest(http.MethodGet, "/api/state", nil))
	if unauthorized.Code != http.StatusUnauthorized {
		t.Fatalf("state status=%d", unauthorized.Code)
	}

	cookie := signInWithLoginLink(t, d, handler)
	state := httptest.NewRecorder()
	request := httptest.NewRequest(http.MethodGet, "/api/state", nil)
	request.AddCookie(cookie)
	handler.ServeHTTP(state, request)
	if state.Code != http.StatusOK || !strings.Contains(state.Body.String(), `"sessions"`) {
		t.Fatalf("state=%d body=%s", state.Code, state.Body.String())
	}

	body, _ := json.Marshal(map[string]string{"action": "send", "sessionId": "from", "message": "hello"})
	mutating := httptest.NewRequest(http.MethodPost, "/api/action", bytes.NewReader(body))
	mutating.Header.Set("Origin", "https://attacker.example")
	mutating.AddCookie(cookie)
	blocked := httptest.NewRecorder()
	handler.ServeHTTP(blocked, mutating)
	if blocked.Code != http.StatusForbidden {
		t.Fatalf("cross-origin action status=%d", blocked.Code)
	}

	tailscale := httptest.NewRequest(http.MethodPost, "/api/action", bytes.NewReader(body))
	tailscale.Header.Set("Origin", "https://agenthail.tailnet.ts.net")
	tailscale.Host = "agenthail.tailnet.ts.net"
	tailscale.AddCookie(cookie)
	allowed := httptest.NewRecorder()
	handler.ServeHTTP(allowed, tailscale)
	if allowed.Code != http.StatusOK {
		t.Fatalf("tailscale action status=%d body=%s", allowed.Code, allowed.Body.String())
	}
}

func TestARouteTheDaemonDoesNotHaveIsNotFoundNotUnauthorized(t *testing.T) {
	d, _, _, _, _ := daemonFixture(t)
	handler := dashboardRouter(d)
	for _, path := range []string{"/api/v1/not-yet", "/api/not-yet"} {
		request := httptest.NewRequest(http.MethodGet, path, nil)
		request.Header.Set("Authorization", "Bearer secret")
		response := httptest.NewRecorder()
		handler.ServeHTTP(response, request)
		var body struct {
			Error struct{ Code string } `json:"error"`
		}
		if response.Code != http.StatusNotFound || json.Unmarshal(response.Body.Bytes(), &body) != nil || body.Error.Code != "unknown_route" {
			t.Fatalf("%s: status=%d body=%s", path, response.Code, response.Body.String())
		}
	}
	other := httptest.NewRecorder()
	handler.ServeHTTP(other, httptest.NewRequest(http.MethodGet, "/not-a-page", nil))
	if other.Code != http.StatusNotFound {
		t.Fatalf("unknown page status=%d", other.Code)
	}
	page := httptest.NewRecorder()
	handler.ServeHTTP(page, httptest.NewRequest(http.MethodGet, "/", nil))
	if page.Code != http.StatusUnauthorized {
		t.Fatalf("the dashboard page still needs its cookie: status=%d", page.Code)
	}
}

func TestDashboardExposesCookieAuthenticatedDesktopVoiceControls(t *testing.T) {
	d, _, _, _, _ := daemonFixture(t)
	handler := dashboardRouter(d)
	unauthorized := httptest.NewRecorder()
	handler.ServeHTTP(unauthorized, httptest.NewRequest(http.MethodGet, "/api/voice", nil))
	if unauthorized.Code != http.StatusUnauthorized {
		t.Fatalf("unauthorized voice status=%d", unauthorized.Code)
	}
	request := httptest.NewRequest(http.MethodGet, "/voice-peer.js", nil)
	request.AddCookie(browserCookie(t, d.Registry))
	response := httptest.NewRecorder()
	handler.ServeHTTP(response, request)
	if response.Code != http.StatusOK || !strings.Contains(response.Body.String(), "agenthailVoiceNotify") {
		t.Fatalf("desktop voice script status=%d body=%s", response.Code, response.Body.String())
	}
	if !strings.Contains(response.Header().Get("Content-Security-Policy"), "wss:") {
		t.Fatalf("desktop voice CSP=%q", response.Header().Get("Content-Security-Policy"))
	}
}

func TestDashboardSearchStoresCodexHistoryResult(t *testing.T) {
	d, registry, fake, _, _ := daemonFixture(t)
	fake.kind = surface.KindCodex
	fake.searchResults = []surface.SessionSearchResult{{Session: surface.Session{ID: "old", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Name: "old project"}, Snippet: "matched text"}}
	response := serveDashboardRequest(dashboardRouter(d), http.MethodGet, "/api/search?surface=codex&q=project", "")
	if response.Code != http.StatusOK || !strings.Contains(response.Body.String(), "matched text") {
		t.Fatalf("status=%d body=%s", response.Code, response.Body.String())
	}
	if _, err := registry.Session("old"); err != nil {
		t.Fatalf("search result was not retained: %v", err)
	}
}

func TestDashboardSearchReturnsSavedResultsWhenCodexSearchFails(t *testing.T) {
	d, registry, fake, _, _ := daemonFixture(t)
	fake.kind = surface.KindCodex
	fake.searchErr = errors.New("app-server timeout")
	if err := registry.RecordObservedSession(surface.Session{ID: "saved", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Name: "saved project"}); err != nil {
		t.Fatal(err)
	}
	response := serveDashboardRequest(dashboardRouter(d), http.MethodGet, "/api/search?surface=codex&q=project", "")
	var body struct {
		Results []struct {
			Session struct {
				ID string `json:"id"`
			} `json:"session"`
		} `json:"results"`
		RemoteError string `json:"remoteError"`
	}
	if response.Code != http.StatusOK || json.Unmarshal(response.Body.Bytes(), &body) != nil || len(body.Results) != 1 || body.Results[0].Session.ID != "saved" || body.RemoteError == "" {
		t.Fatalf("status=%d body=%s", response.Code, response.Body.String())
	}
}

func TestDashboardCompactUsesTypedClaudeControl(t *testing.T) {
	_, registry, _, _, _ := daemonFixture(t)
	session := surface.Session{ID: "claude", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Name: "claude", Status: surface.StatusBusy}
	if err := registry.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	fake := &daemonSurface{
		kind:         surface.KindClaude,
		sessions:     map[string]surface.Session{session.ID: session},
		observations: map[string]*surface.TurnObservation{session.ID: {Status: surface.StatusBusy, ActiveTurnID: "turn"}},
		rejectBusy:   true,
		accepted:     true,
		caps:         surface.Capabilities{Compact: true},
	}
	response := serveDashboardRequest(dashboardRouter(newTestDaemon(t, registry, []surface.Surface{fake})), http.MethodPost, "/api/action", `{"action":"compact","sessionId":"claude"}`)
	if response.Code != http.StatusOK || registry.QueueCount(session.ID) != 1 || !strings.Contains(response.Body.String(), `"evidence":"queued"`) || fake.compactCalls.Load() != 0 {
		t.Fatalf("status=%d queue=%d body=%s", response.Code, registry.QueueCount(session.ID), response.Body.String())
	}
}

func TestASendThatMayNotQueueIsRefusedByABusyTarget(t *testing.T) {
	_, registry, _, _, _ := daemonFixture(t)
	session := surface.Session{ID: "claude", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Name: "claude", Status: surface.StatusBusy}
	if err := registry.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	fake := &daemonSurface{
		kind:         surface.KindClaude,
		sessions:     map[string]surface.Session{session.ID: session},
		observations: map[string]*surface.TurnObservation{session.ID: {Status: surface.StatusBusy, ActiveTurnID: "turn"}},
		rejectBusy:   true,
		accepted:     true,
	}
	router := dashboardRouter(newTestDaemon(t, registry, []surface.Surface{fake}))
	response := serveDashboardRequest(router, http.MethodPost, "/api/action", `{"action":"send","sessionId":"claude","message":"now or never","noQueue":true}`)
	if response.Code == http.StatusOK || !strings.Contains(response.Body.String(), delivery.ErrTargetBusy.Error()) || registry.QueueCount(session.ID) != 0 {
		t.Fatalf("status=%d queue=%d body=%s, want a busy refusal and nothing queued", response.Code, registry.QueueCount(session.ID), response.Body.String())
	}
	response = serveDashboardRequest(router, http.MethodPost, "/api/action", `{"action":"send","sessionId":"claude","message":"when it can"}`)
	if response.Code != http.StatusOK || registry.QueueCount(session.ID) != 1 {
		t.Fatalf("status=%d queue=%d body=%s, want the send queued", response.Code, registry.QueueCount(session.ID), response.Body.String())
	}
}

func TestDashboardSteerReturnsDeliveryEvidence(t *testing.T) {
	_, registry, _, _, _ := daemonFixture(t)
	session := surface.Session{ID: "codex", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Name: "codex", Status: surface.StatusBusy, Transport: "desktop"}
	if err := registry.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	fake := &daemonSurface{
		kind:         surface.KindCodex,
		sessions:     map[string]surface.Session{session.ID: session},
		observations: map[string]*surface.TurnObservation{session.ID: {Status: surface.StatusBusy, ActiveTurnID: "turn"}},
		accepted:     true,
		caps:         surface.Capabilities{Steer: true},
	}
	response := serveDashboardRequest(dashboardRouter(newTestDaemon(t, registry, []surface.Surface{fake})), http.MethodPost, "/api/action", `{"action":"steer","sessionId":"codex","message":"focus on tests"}`)
	var body struct {
		Result struct {
			Evidence string `json:"evidence"`
		} `json:"result"`
	}
	if response.Code != http.StatusOK {
		t.Fatalf("status=%d body=%s", response.Code, response.Body.String())
	}
	if err := json.Unmarshal(response.Body.Bytes(), &body); err != nil {
		t.Fatal(err)
	}
	if body.Result.Evidence != string(surface.EvidenceDelivered) {
		t.Fatalf("status=%d body=%s", response.Code, response.Body.String())
	}
}

func TestDashboardAliasesAndRealiasesSession(t *testing.T) {
	d, registry, _, _, _ := daemonFixture(t)
	handler := dashboardRouter(d)
	setAlias := func(name string) *httptest.ResponseRecorder {
		body, _ := json.Marshal(map[string]string{"action": "alias", "sessionId": "from", "alias": name})
		request := httptest.NewRequest(http.MethodPost, "/api/action", bytes.NewReader(body))
		request.Header.Set("Origin", "http://example.test")
		request.Host = "example.test"
		request.AddCookie(browserCookie(t, d.Registry))
		response := httptest.NewRecorder()
		handler.ServeHTTP(response, request)
		return response
	}
	if response := setAlias("reviewer"); response.Code != http.StatusOK {
		t.Fatalf("first alias status=%d body=%s", response.Code, response.Body.String())
	}
	if response := setAlias("shipper"); response.Code != http.StatusOK {
		t.Fatalf("second alias status=%d body=%s", response.Code, response.Body.String())
	}
	if err := registry.SetAlias("taken", "to"); err != nil {
		t.Fatal(err)
	}
	if response := setAlias("@taken"); response.Code != http.StatusConflict || !strings.Contains(response.Body.String(), "@taken is already used by another session") {
		t.Fatalf("taken alias status=%d body=%s", response.Code, response.Body.String())
	}
	if owner, err := registry.LookupAlias("taken"); err != nil || owner != "to" {
		t.Fatalf("taken alias moved: owner=%q err=%v", owner, err)
	}
	if _, err := registry.LookupAlias("reviewer"); !errors.Is(err, sql.ErrNoRows) {
		t.Fatalf("old alias still resolves: %v", err)
	}
	alias, err := registry.ReverseAlias("from")
	if err != nil || alias != "shipper" {
		t.Fatalf("alias=%q err=%v", alias, err)
	}
	state := httptest.NewRecorder()
	request := httptest.NewRequest(http.MethodGet, "/api/state", nil)
	request.AddCookie(browserCookie(t, d.Registry))
	handler.ServeHTTP(state, request)
	if state.Code != http.StatusOK || !strings.Contains(state.Body.String(), `"alias":"shipper"`) {
		t.Fatalf("state=%d body=%s", state.Code, state.Body.String())
	}
	history := httptest.NewRecorder()
	request = httptest.NewRequest(http.MethodGet, "/api/history?limit=10", nil)
	request.AddCookie(browserCookie(t, d.Registry))
	handler.ServeHTTP(history, request)
	if history.Code != http.StatusOK || !strings.Contains(history.Body.String(), `"kind":"identified"`) || !strings.Contains(history.Body.String(), `"result":"@shipper"`) {
		t.Fatalf("history=%d body=%s", history.Code, history.Body.String())
	}
}

func TestDashboardSnapshotCarriesCodexRuntimeProblemAndRepair(t *testing.T) {
	for _, test := range []struct {
		name    string
		runtime surface.RuntimeStatus
		health  string
		repair  string
	}{
		{name: "bridge closed", runtime: surface.RuntimeStatus{Name: "Codex Desktop bridge", Problem: surface.RuntimeBridgeUnavailable, Detail: "bridge closed"}, health: "degraded", repair: "codex-launch"},
		{name: "managed runtime stopped", runtime: surface.RuntimeStatus{Name: "Codex managed app-server", Problem: surface.RuntimeStopped, Detail: "socket missing"}, health: "degraded", repair: "runtime-ensure"},
		{name: "standalone missing", runtime: surface.RuntimeStatus{Name: "Codex managed app-server", Problem: surface.RuntimeCodexMissing, Detail: "no standalone"}, health: "degraded"},
		{name: "healthy with a note", runtime: surface.RuntimeStatus{Name: "Codex Desktop bridge", Reachable: true, Durable: true, Notes: []surface.RuntimeNote{{Problem: surface.RuntimeCodexMissing, Message: "managed terminals unavailable", Remediation: "install"}}}, health: "healthy"},
	} {
		t.Run(test.name, func(t *testing.T) {
			_, registry, _, _, _ := daemonFixture(t)
			adapter := &healthDaemonSurface{daemonSurface: &daemonSurface{kind: surface.KindCodex}, runtime: test.runtime}
			d := newTestDaemon(t, registry, []surface.Surface{adapter})
			d.discoverCatalog(context.Background())
			request := httptest.NewRequest(http.MethodGet, "/api/v1/snapshot", nil)
			request.Header.Set("Authorization", "Bearer secret")
			response := httptest.NewRecorder()
			dashboardRouter(d).ServeHTTP(response, request)
			var snapshot dashboardState
			if response.Code != http.StatusOK || json.Unmarshal(response.Body.Bytes(), &snapshot) != nil || len(snapshot.Surfaces) != 1 {
				t.Fatalf("status=%d body=%s", response.Code, response.Body.String())
			}
			entry := snapshot.Surfaces[0]
			if entry.Health != test.health || entry.RepairAction != test.repair || entry.Runtime == nil || entry.Runtime.Problem != test.runtime.Problem || len(entry.Runtime.Notes) != len(test.runtime.Notes) {
				t.Fatalf("entry=%+v runtime=%+v", entry, entry.Runtime)
			}
			event := latestSurfaceHealthEvent(t, d)
			if event.Health != entry.Health || event.Detail != entry.HealthDetail || event.Runtime == nil || event.Runtime.Problem != entry.Runtime.Problem || len(event.Runtime.Notes) != len(entry.Runtime.Notes) {
				t.Fatalf("stream event %+v disagrees with snapshot %+v", event, entry)
			}
		})
	}
}

type surfaceHealthEvent struct {
	Health  string                 `json:"health"`
	Detail  string                 `json:"detail"`
	Runtime *surface.RuntimeStatus `json:"runtime"`
}

func latestSurfaceHealthEvent(t *testing.T, d *Daemon) surfaceHealthEvent {
	t.Helper()
	window, err := d.Registry.CatalogEventsAfter(0, 1000)
	if err != nil {
		t.Fatal(err)
	}
	for index := len(window.Events) - 1; index >= 0; index-- {
		if window.Events[index].Type == "surface.health" {
			var event surfaceHealthEvent
			if err := json.Unmarshal(window.Events[index].Payload, &event); err != nil {
				t.Fatal(err)
			}
			return event
		}
	}
	t.Fatal("no surface.health event")
	return surfaceHealthEvent{}
}

func TestCatalogStreamPublishesANoteThatAppearsWhileHealthy(t *testing.T) {
	_, registry, _, _, _ := daemonFixture(t)
	adapter := &healthDaemonSurface{daemonSurface: &daemonSurface{kind: surface.KindCodex}, runtime: surface.RuntimeStatus{Name: "Codex Desktop bridge", Reachable: true, Durable: true}}
	d := newTestDaemon(t, registry, []surface.Surface{adapter})
	d.discoverCatalog(context.Background())
	if event := latestSurfaceHealthEvent(t, d); event.Health != "healthy" || event.Runtime == nil || len(event.Runtime.Notes) != 0 {
		t.Fatalf("event=%+v", event)
	}
	adapter.runtime.Notes = []surface.RuntimeNote{{Problem: surface.RuntimeCodexMissing, Message: "managed terminals unavailable", Remediation: "install"}}
	d.discoverCatalog(context.Background())
	if event := latestSurfaceHealthEvent(t, d); event.Health != "healthy" || event.Runtime == nil || len(event.Runtime.Notes) != 1 {
		t.Fatalf("a note that appeared while healthy was not published: %+v", event)
	}
}

func TestDashboardRepairsManagedRuntime(t *testing.T) {
	_, registry, _, _, _ := daemonFixture(t)
	base := &daemonSurface{kind: surface.KindCodex}
	adapter := &runtimeDaemonSurface{daemonSurface: base}
	d := newTestDaemon(t, registry, []surface.Surface{adapter})
	handler := dashboardRouter(d)
	body, _ := json.Marshal(map[string]string{"action": "runtime-ensure"})
	request := httptest.NewRequest(http.MethodPost, "/api/action", bytes.NewReader(body))
	request.Header.Set("Origin", "http://example.test")
	request.Host = "example.test"
	request.AddCookie(browserCookie(t, d.Registry))
	response := httptest.NewRecorder()
	handler.ServeHTTP(response, request)
	if response.Code != http.StatusOK || adapter.ensureCalls.Load() != 1 {
		t.Fatalf("status=%d calls=%d body=%s", response.Code, adapter.ensureCalls.Load(), response.Body.String())
	}
}

func TestDashboardListsModelsForNewConversation(t *testing.T) {
	d, _, fake, _, _ := daemonFixture(t)
	fake.modelOptions = []surface.ModelOption{{ID: "gpt-5.6-sol", DisplayName: "GPT-5.6 Sol", Default: true}}
	handler := dashboardRouter(d)
	request := httptest.NewRequest(http.MethodGet, "/api/models?surface=codex", nil)
	request.AddCookie(browserCookie(t, d.Registry))
	response := httptest.NewRecorder()
	handler.ServeHTTP(response, request)
	if response.Code != http.StatusOK || !strings.Contains(response.Body.String(), `"id":"gpt-5.6-sol"`) {
		t.Fatalf("status=%d body=%s", response.Code, response.Body.String())
	}
}

func TestDashboardStartsWritableCodexConversation(t *testing.T) {
	d, registry, fake, _, _ := daemonFixture(t)
	handler := dashboardRouter(d)
	cwd := t.TempDir()
	body, _ := json.Marshal(map[string]string{
		"action": "session-create", "surface": "codex", "message": "Build this", "cwd": cwd,
		"model": "gpt-5.6-sol", "approvalPolicy": "on-request", "alias": "builder",
	})
	request := httptest.NewRequest(http.MethodPost, "/api/action", bytes.NewReader(body))
	request.Header.Set("Origin", "http://example.test")
	request.Host = "example.test"
	request.AddCookie(browserCookie(t, d.Registry))
	response := httptest.NewRecorder()
	handler.ServeHTTP(response, request)
	if response.Code != http.StatusCreated {
		t.Fatalf("status=%d body=%s", response.Code, response.Body.String())
	}
	if len(fake.startOptions) != 1 || fake.startOptions[0].Cwd != cwd || fake.startOptions[0].Model != "gpt-5.6-sol" || fake.startOptions[0].ApprovalPolicy != "on-request" {
		t.Fatalf("options=%+v", fake.startOptions)
	}
	session, err := registry.Session("started")
	if err != nil || session.Transport != "managed" {
		t.Fatalf("session=%+v err=%v", session, err)
	}
	if alias, err := registry.ReverseAlias("started"); err != nil || alias != "builder" {
		t.Fatalf("alias=%q err=%v", alias, err)
	}
	history, err := registry.ListHistory(5, "started")
	if err != nil || len(history) != 1 || history[0].Kind != "sent" || history[0].Result != "started-turn" {
		t.Fatalf("history=%+v err=%v", history, err)
	}
}

func TestDashboardReturnsCreatedSessionWhenInitialDeliveryIsUnknown(t *testing.T) {
	d, registry, fake, _, _ := daemonFixture(t)
	fake.startErr = surface.DeliveryOutcomeUnknown(errors.New("turn outcome unknown"))
	handler := dashboardRouter(d)
	body, _ := json.Marshal(map[string]string{"action": "session-create", "surface": "codex", "message": "Build this", "cwd": t.TempDir()})
	request := httptest.NewRequest(http.MethodPost, "/api/action", bytes.NewReader(body))
	request.Header.Set("Origin", "http://example.test")
	request.Host = "example.test"
	request.AddCookie(browserCookie(t, d.Registry))
	response := httptest.NewRecorder()
	handler.ServeHTTP(response, request)
	if response.Code != http.StatusAccepted || !strings.Contains(response.Body.String(), `"status":"submitted"`) || !strings.Contains(response.Body.String(), `"accepted":true`) || !strings.Contains(response.Body.String(), `"retryable":false`) || !strings.Contains(response.Body.String(), `"deliveryId":`) || !strings.Contains(response.Body.String(), `"id":"started"`) || !strings.Contains(response.Body.String(), `"detail":"Submitted to codex:started."`) || strings.Contains(strings.ToLower(response.Body.String()), "unresolved") || strings.Contains(strings.ToLower(response.Body.String()), "confirm") || strings.Contains(strings.ToLower(response.Body.String()), "inspect") || strings.Contains(strings.ToLower(response.Body.String()), "retrying") {
		t.Fatalf("status=%d body=%s", response.Code, response.Body.String())
	}
	if _, err := registry.Session("started"); err != nil {
		t.Fatalf("created session was not registered: %v", err)
	}
	history, err := registry.ListHistory(5, "started")
	if err != nil || len(history) != 1 || history[0].Kind != "submitted" {
		t.Fatalf("history=%+v err=%v", history, err)
	}
	var responseBody map[string]any
	if err := json.Unmarshal(response.Body.Bytes(), &responseBody); err != nil {
		t.Fatal(err)
	}
	deliveryID, ok := responseBody["deliveryId"].(float64)
	if !ok || deliveryID <= 0 {
		t.Fatalf("body=%s", response.Body.String())
	}
	intent, err := registry.DeliveryIntent(int64(deliveryID))
	if err != nil || intent.TargetSessionID != "started" || intent.Status != "submitted" {
		t.Fatalf("intent=%+v err=%v", intent, err)
	}
}

func TestDashboardRecordsDefinitiveInitialDeliveryFailure(t *testing.T) {
	d, registry, fake, _, _ := daemonFixture(t)
	fake.startErr = errors.New("initial message rejected")
	handler := dashboardRouter(d)
	body, _ := json.Marshal(map[string]string{"action": "session-create", "surface": "codex", "message": "Build this", "cwd": t.TempDir()})
	request := httptest.NewRequest(http.MethodPost, "/api/action", bytes.NewReader(body))
	request.Header.Set("Origin", "http://example.test")
	request.Host = "example.test"
	request.AddCookie(browserCookie(t, d.Registry))
	response := httptest.NewRecorder()
	handler.ServeHTTP(response, request)
	var reply struct {
		Error struct {
			Code string `json:"code"`
		} `json:"error"`
		DeliveryID int64            `json:"deliveryId"`
		Session    *surface.Session `json:"session"`
	}
	if response.Code != http.StatusBadGateway || json.Unmarshal(response.Body.Bytes(), &reply) != nil || reply.Error.Code != "initial_turn_failed" || reply.DeliveryID <= 0 || reply.Session == nil || strings.Contains(response.Body.String(), `"accepted":true`) {
		t.Fatalf("status=%d body=%s", response.Code, response.Body.String())
	}
	asks := openDeliveryAsks(t, registry)
	if len(asks) != 1 || asks[0].SessionID != "started" || asks[0].RoutedTo != "person" || asks[0].Ref != fmt.Sprintf("intent:%d:0:failed", reply.DeliveryID) || !strings.Contains(asks[0].Questions[0].Question, "Build this") {
		t.Fatalf("asks=%+v, want the person asked about the rejected first message", asks)
	}
	if got := registry.QueueCount(surface.PersonSessionID); got != 0 {
		t.Fatalf("%d failure notices queued for the person, who reads the session itself", got)
	}
}

func TestAFirstMessageInterruptedBeforeItWasSentIsNotADeliveryFailure(t *testing.T) {
	d, registry, fake, _, _ := daemonFixture(t)
	fake.startErr = surface.DeliveryUnavailable(fmt.Errorf("%w: stopped", surface.ErrInterruptedBeforeSend))
	handler := dashboardRouter(d)
	body, _ := json.Marshal(map[string]string{"action": "session-create", "surface": "codex", "message": "Build this", "cwd": t.TempDir()})
	request := httptest.NewRequest(http.MethodPost, "/api/action", bytes.NewReader(body))
	request.Header.Set("Origin", "http://example.test")
	request.Host = "example.test"
	request.AddCookie(browserCookie(t, d.Registry))
	response := httptest.NewRecorder()
	handler.ServeHTTP(response, request)
	var reply struct {
		OK      bool             `json:"ok"`
		Sent    *bool            `json:"sent"`
		Session *surface.Session `json:"session"`
	}
	if response.Code != http.StatusCreated || json.Unmarshal(response.Body.Bytes(), &reply) != nil || !reply.OK || reply.Sent == nil || *reply.Sent || reply.Session == nil {
		t.Fatalf("status=%d body=%s", response.Code, response.Body.String())
	}
	if asks := openDeliveryAsks(t, registry); len(asks) != 0 {
		t.Fatalf("asks=%+v, want no delivery problem for a message that was never sent", asks)
	}
}

func TestDashboardStartCwdExpandsHomeAndRejectsFiles(t *testing.T) {
	home := t.TempDir()
	t.Setenv("HOME", home)
	project := filepath.Join(home, "project")
	if err := os.Mkdir(project, 0700); err != nil {
		t.Fatal(err)
	}
	resolved, err := dashboardStartCwd("~/project")
	if err != nil || resolved != project {
		t.Fatalf("resolved=%q err=%v", resolved, err)
	}
	file := filepath.Join(home, "file")
	if err := os.WriteFile(file, nil, 0600); err != nil {
		t.Fatal(err)
	}
	if _, err := dashboardStartCwd(file); err == nil {
		t.Fatalf("err=%v", err)
	}
}

func TestDashboardCreatesAndRegistersNotionThread(t *testing.T) {
	registry, err := registrypkg.Open(filepath.Join(t.TempDir(), "registry.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { registry.Close() })
	const threadID = "3978aba0-0606-80ac-a1ae-00a9eb229fc0"
	fake := &daemonSurface{kind: surface.KindNotion, sessions: map[string]surface.Session{}, observations: map[string]*surface.TurnObservation{}, accepted: true, turnID: threadID}
	handler := newTestDaemon(t, registry, []surface.Surface{fake}).dashboardHandler(&dashboardServer{token: "secret"})
	body, _ := json.Marshal(map[string]string{"action": "notion-create", "message": "Research the launch", "alias": "research", "model": "fast"})
	request := httptest.NewRequest(http.MethodPost, "/api/action", bytes.NewReader(body))
	request.Header.Set("Origin", "http://example.test")
	request.Host = "example.test"
	request.AddCookie(browserCookie(t, registry))
	response := httptest.NewRecorder()
	handler.ServeHTTP(response, request)
	if response.Code != http.StatusCreated || !strings.Contains(response.Body.String(), threadID) || !strings.Contains(response.Body.String(), `"deliveredAs":"turn"`) || len(fake.sent) != 1 || fake.sent[0] != "Research the launch" || len(fake.models) != 1 || fake.models[0] != "fast" {
		t.Fatalf("status=%d sent=%v models=%v body=%s", response.Code, fake.sent, fake.models, response.Body.String())
	}
	session, err := registry.Session(threadID)
	if err != nil || session.Name != "research" || session.Surface != surface.KindNotion {
		t.Fatalf("session=%+v err=%v", session, err)
	}
	resolved, err := registry.ResolveTarget("research")
	if err != nil || resolved != threadID {
		t.Fatalf("resolved=%q err=%v", resolved, err)
	}
	history, err := registry.ListHistory(5, threadID)
	if err != nil || len(history) != 1 || history[0].SessionID != threadID || history[0].Kind != "sent" {
		t.Fatalf("history=%+v err=%v", history, err)
	}
}

func TestDashboardStreamsSelectedSessionOverSSE(t *testing.T) {
	d, _, fake, _, _ := daemonFixture(t)
	fake.caps = surface.Capabilities{Stream: true}
	fake.streamEvents = []surface.StreamEvent{{Kind: "context", Context: &surface.ContextUsage{UsedTokens: 90000, ContextWindow: 200000}}, {Kind: "text", Text: "hello"}, {Kind: "tool_use", Text: "tests"}, {Kind: "done"}}
	handler := dashboardRouter(d)
	server := httptest.NewServer(handler)
	defer server.Close()
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	request, err := http.NewRequestWithContext(ctx, http.MethodGet, server.URL+"/api/session-stream?id=from&after=0", nil)
	if err != nil {
		t.Fatal(err)
	}
	request.AddCookie(browserCookie(t, d.Registry))
	response, err := http.DefaultClient.Do(request)
	if err != nil {
		t.Fatal(err)
	}
	defer response.Body.Close()
	if response.StatusCode != http.StatusOK || !strings.Contains(response.Header.Get("Content-Type"), "text/event-stream") {
		t.Fatalf("status=%d headers=%v", response.StatusCode, response.Header)
	}
	// Context is session state, not a transcript row: it may come before or
	// after the text, since a restarted stream replaces it with a later seq.
	reader := bufio.NewReader(response.Body)
	var rows []string
	for {
		line, readErr := reader.ReadString('\n')
		if readErr != nil {
			t.Fatalf("stream ended before the context usage, after %v: %v", rows, readErr)
		}
		if !strings.HasPrefix(line, "data: ") {
			continue
		}
		rows = append(rows, line)
		if strings.Contains(line, `"kind":"context"`) {
			if !strings.Contains(line, `"usedTokens":90000`) {
				t.Fatalf("context row=%s", line)
			}
			return
		}
	}
}

func TestDashboardShutdownCancelsActiveStreams(t *testing.T) {
	serverCtx, cancel := context.WithCancelCause(context.Background())
	started := make(chan struct{})
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	dashboard := &dashboardServer{cancel: cancel}
	dashboard.server = &http.Server{
		BaseContext: func(net.Listener) context.Context { return serverCtx },
		Handler: http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			close(started)
			w.Header().Set("Content-Type", "text/event-stream")
			w.WriteHeader(http.StatusOK)
			w.(http.Flusher).Flush()
			<-r.Context().Done()
		}),
	}
	go dashboard.server.Serve(listener)
	requestDone := make(chan error, 1)
	go func() {
		response, requestErr := http.Get("http://" + listener.Addr().String())
		if response != nil {
			response.Body.Close()
		}
		requestDone <- requestErr
	}()
	select {
	case <-started:
	case <-time.After(time.Second):
		t.Fatal("stream did not start")
	}
	if err := dashboard.shutdown(); err != nil {
		t.Fatalf("shutdown: %v", err)
	}
	select {
	case <-requestDone:
	case <-time.After(time.Second):
		t.Fatal("stream request survived shutdown")
	}
}

func TestDashboardShutdownWaitsForARequestInFlight(t *testing.T) {
	serverCtx, cancel := context.WithCancelCause(context.Background())
	started, release := make(chan struct{}), make(chan struct{})
	var finished atomic.Bool
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	dashboard := &dashboardServer{cancel: cancel}
	dashboard.server = &http.Server{
		BaseContext: func(net.Listener) context.Context { return serverCtx },
		Handler: http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			close(started)
			<-release
			finished.Store(true)
		}),
	}
	go dashboard.server.Serve(listener)
	go func() {
		if response, requestErr := http.Get("http://" + listener.Addr().String()); requestErr == nil {
			response.Body.Close()
		}
	}()
	<-started
	go func() {
		time.Sleep(100 * time.Millisecond)
		close(release)
	}()
	if err := dashboard.shutdown(); err != nil {
		t.Fatalf("shutdown: %v", err)
	}
	if !finished.Load() {
		t.Fatal("shutdown returned while a request could still write to the registry")
	}
}

func TestEffectiveCapabilitiesMakeUnloadedCodexReadOnly(t *testing.T) {
	effective := surface.EffectiveCapabilities(&daemonSurface{kind: surface.KindCodex, caps: surface.Capabilities{Send: true, Model: true}}, &surface.Session{Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.SessionStatus("notLoaded")})
	if !effective.ReadOnly || effective.ReadOnlyReason == "" || effective.Send || effective.Model {
		t.Fatalf("effective=%+v", effective)
	}
}

func TestEffectiveCapabilitiesKeepUnloadedDesktopThreadWritable(t *testing.T) {
	capabilities := surface.Capabilities{Send: true, Model: true}
	effective := surface.EffectiveCapabilities(&daemonSurface{kind: surface.KindCodex, caps: capabilities}, &surface.Session{Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.SessionStatus("notLoaded"), Source: "vscode", Transport: "desktop"})
	if effective.ReadOnly || effective.ReadOnlyReason != "" || !effective.Send || !effective.Model {
		t.Fatalf("effective=%+v", effective)
	}
}

func TestEffectiveCapabilitiesKeepManagedDesktopThreadWritable(t *testing.T) {
	capabilities := surface.Capabilities{Send: true, Steer: true, Compact: true, Model: true}
	session := surface.Session{Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexAppServer, Status: surface.StatusIdle, Source: "vscode", Transport: "managed"}
	effective := surface.EffectiveCapabilities(&daemonSurface{kind: surface.KindCodex, caps: capabilities}, &session)
	if effective.ReadOnly || effective.ReadOnlyReason != "" || !effective.Send || !effective.Steer || !effective.Compact || !effective.Model {
		t.Fatalf("effective=%+v", effective)
	}
}

func TestEffectiveCapabilitiesDisableUnbridgedDesktopThread(t *testing.T) {
	capabilities := surface.Capabilities{Send: true, Model: true}
	effective := surface.EffectiveCapabilities(&daemonSurface{kind: surface.KindCodex, caps: capabilities}, &surface.Session{Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusIdle, Source: "vscode", Transport: "readOnly"})
	if !effective.ReadOnly || effective.Send || effective.Model || !strings.Contains(effective.ReadOnlyReason, "agenthail launch codex") {
		t.Fatalf("effective=%+v", effective)
	}
}

func TestEffectiveCapabilitiesMakePlainCodexTerminalReadOnly(t *testing.T) {
	effective := surface.EffectiveCapabilities(&daemonSurface{kind: surface.KindCodex, caps: surface.Capabilities{Send: true, Steer: true, Compact: true}}, &surface.Session{Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusIdle, Source: "cli", Transport: "readOnly"})
	if !effective.ReadOnly || effective.ReadOnlyReason == "" || effective.Send || effective.Steer || effective.Compact {
		t.Fatalf("effective=%+v", effective)
	}
}

func TestOnlyAMessageWhoseOutcomeIsUnknownBecomesADeliveryAsk(t *testing.T) {
	d, registry, _, _, target := daemonFixture(t)
	if _, err := registry.QueueMessageWithOptions(target.ID, "requires a decision", "", surface.SendOptions{SourceSessionID: surface.PersonSessionID}); err != nil {
		t.Fatal(err)
	}
	d.syncDeliveryAsks()
	if asks := openDeliveryAsks(t, registry); len(asks) != 0 {
		t.Fatalf("pending message asks=%+v", asks)
	}
	item, err := registry.ClaimNextMessage(target.ID, time.Now())
	if err != nil || item == nil {
		t.Fatalf("item=%+v err=%v", item, err)
	}
	if err := registry.DeadLetterUnknown(item.ID, errors.New("connection closed")); err != nil {
		t.Fatal(err)
	}
	asks := openDeliveryAsks(t, registry)
	if len(asks) != 1 || asks[0].SessionID != target.ID || asks[0].Ref != fmt.Sprintf("queue:%d:dead", item.ID) {
		t.Fatalf("dead message asks=%+v", asks)
	}
	if _, err := registry.CancelMessage(item.ID); err != nil {
		t.Fatal(err)
	}
	if asks := openDeliveryAsks(t, registry); len(asks) != 0 {
		t.Fatalf("canceled message asks=%+v", asks)
	}
}

func TestDashboardRejectsReadOnlyCodexRoutingDestination(t *testing.T) {
	daemon, registry, _, _, target := daemonFixture(t)
	handler := dashboardRouter(daemon)
	target.Source = "cli"
	target.Transport = "readOnly"
	if err := registry.RecordObservedSession(target); err != nil {
		t.Fatal(err)
	}
	if _, err := registry.CreateChannel("reviewers"); err != nil {
		t.Fatal(err)
	}
	queueID := queueFromPerson(t, registry, target.ID, "do not retry", "")
	if _, err := registry.ClaimNextMessage(target.ID, time.Now()); err != nil {
		t.Fatal(err)
	}
	if err := registry.NackMessage(queueID, fmt.Errorf("read only"), time.Now(), 1); err != nil {
		t.Fatal(err)
	}
	retry := deliveryAskByRef(t, registry, fmt.Sprintf("queue:%d:dead", queueID))
	for _, body := range []string{
		`{"action":"channel-add","channel":"reviewers","targetId":"to"}`,
		`{"action":"relay-add","fromId":"from","toId":"to","pattern":".*"}`,
		answerBody(retry, "retry"),
	} {
		response := serveDashboardRequest(handler, http.MethodPost, "/api/action", body)
		if response.Code != http.StatusConflict {
			t.Fatalf("body=%s code=%d", response.Body.String(), response.Code)
		}
	}
	item, err := registry.QueueItem(queueID, nil)
	if err != nil || item.Status != "dead" {
		t.Fatalf("item=%+v err=%v", item, err)
	}
	if reopened := deliveryAskByRef(t, registry, retry.Ref); reopened.ID != retry.ID {
		t.Fatalf("ask=%+v, want the refused retry left open", reopened)
	}
	members, err := registry.ChannelMembers("reviewers")
	if err != nil || len(members) != 0 {
		t.Fatalf("members=%v err=%v", members, err)
	}
	routes, err := registry.ListRoutes()
	if err != nil || len(routes) != 0 {
		t.Fatalf("routes=%v err=%v", routes, err)
	}
	if err := registry.AddToChannel("reviewers", target.ID); err != nil {
		t.Fatal(err)
	}
	response := serveDashboardRequest(handler, http.MethodPost, "/api/action", `{"action":"channel-send","channel":"reviewers","message":"handoff"}`)
	if response.Code != http.StatusConflict {
		t.Fatalf("body=%s code=%d", response.Body.String(), response.Code)
	}
}

func TestDashboardChannelSendCountsSubmittedSeparately(t *testing.T) {
	d, registry, fake, _, to := daemonFixture(t)
	if _, err := registry.CreateChannel("reviewers"); err != nil {
		t.Fatal(err)
	}
	if err := registry.AddToChannel("reviewers", to.ID); err != nil {
		t.Fatal(err)
	}
	fake.sendErr = surface.DeliveryOutcomeUnknown(context.DeadlineExceeded)
	response := serveDashboardRequest(dashboardRouter(d), http.MethodPost, "/api/action", `{"action":"channel-send","channel":"reviewers","message":"handoff"}`)
	var body map[string]any
	if err := json.Unmarshal(response.Body.Bytes(), &body); err != nil || response.Code != http.StatusOK {
		t.Fatalf("body=%s code=%d err=%v", response.Body.String(), response.Code, err)
	}
	if body["submitted"] != float64(1) || body["sent"] != float64(0) {
		t.Fatalf("body=%v", body)
	}
}

func TestDashboardChannelSendSkipsTheSendingMember(t *testing.T) {
	d, registry, fake, from, to := daemonFixture(t)
	for _, channel := range []string{"reviewers", "solo"} {
		if _, err := registry.CreateChannel(channel); err != nil {
			t.Fatal(err)
		}
		if err := registry.AddToChannel(channel, from.ID); err != nil {
			t.Fatal(err)
		}
	}
	if err := registry.AddToChannel("reviewers", to.ID); err != nil {
		t.Fatal(err)
	}
	response := serveDashboardRequest(dashboardRouter(d), http.MethodPost, "/api/action", `{"action":"channel-send","channel":"reviewers","message":"handoff","sourceSessionId":"from"}`)
	var body map[string]any
	if err := json.Unmarshal(response.Body.Bytes(), &body); err != nil || response.Code != http.StatusOK || body["sent"] != float64(1) || len(fake.sent) != 1 {
		t.Fatalf("code=%d body=%s sent=%q", response.Code, response.Body.String(), fake.sent)
	}
	response = serveDashboardRequest(dashboardRouter(d), http.MethodPost, "/api/action", `{"action":"channel-send","channel":"solo","message":"handoff","sourceSessionId":"from"}`)
	if response.Code != http.StatusBadRequest || len(fake.sent) != 1 {
		t.Fatalf("a sender alone in its channel got its own message: code=%d sent=%q", response.Code, fake.sent)
	}
}

func TestDashboardChannelPreservesMemberIdentity(t *testing.T) {
	d, registry, _, from, _ := daemonFixture(t)
	if _, err := registry.CreateChannel("reviewers"); err != nil {
		t.Fatal(err)
	}
	if err := registry.AddToChannel("reviewers", from.ID); err != nil {
		t.Fatal(err)
	}
	state := readDashboardState(t, dashboardRouter(d))
	if len(state.Channels) != 1 || len(state.Channels[0].Members) != 1 || len(state.Channels[0].MemberDetails) != 1 {
		t.Fatalf("channels=%+v", state.Channels)
	}
	member := state.Channels[0].MemberDetails[0]
	if member.ID != from.ID || member.Display != state.Channels[0].Members[0] {
		t.Fatalf("member=%+v display=%q", member, state.Channels[0].Members[0])
	}
}

func TestDashboardStateReadsCatalogWithoutProviderDiscovery(t *testing.T) {
	d, _, fake, _, _ := daemonFixture(t)
	dashboard := &dashboardServer{token: "secret"}
	handler := d.dashboardHandler(dashboard)
	for i := 0; i < 2; i++ {
		req := httptest.NewRequest(http.MethodGet, "/api/state", nil)
		req.AddCookie(browserCookie(t, d.Registry))
		res := httptest.NewRecorder()
		handler.ServeHTTP(res, req)
		if res.Code != http.StatusOK {
			t.Fatalf("state request %d status=%d body=%s", i, res.Code, res.Body.String())
		}
	}
	if got := fake.listCalls.Load(); got != 0 {
		t.Fatalf("surface list called %d times, want snapshot to read only the catalog", got)
	}
	d.publishEvent("session.updated", "from", nil)
	request := httptest.NewRequest(http.MethodGet, "/api/state", nil)
	request.AddCookie(browserCookie(t, d.Registry))
	response := httptest.NewRecorder()
	handler.ServeHTTP(response, request)
	if response.Code != http.StatusOK {
		t.Fatalf("state after event status=%d body=%s", response.Code, response.Body.String())
	}
	if got := fake.listCalls.Load(); got != 0 {
		t.Fatalf("surface list called %d times after event, want snapshot to read only the catalog", got)
	}
}

func TestDashboardHistoryIsAuthorizedAndPaginated(t *testing.T) {
	d, registry, _, _, _ := daemonFixture(t)
	for i := 0; i < 4; i++ {
		if err := registry.RecordHistory(registrypkg.HistoryEntry{Kind: "sent", Message: fmt.Sprintf("message %d", i)}); err != nil {
			t.Fatal(err)
		}
	}
	handler := dashboardRouter(d)
	unauthorized := httptest.NewRecorder()
	handler.ServeHTTP(unauthorized, httptest.NewRequest(http.MethodGet, "/api/history?limit=2", nil))
	if unauthorized.Code != http.StatusUnauthorized {
		t.Fatalf("unauthorized status=%d", unauthorized.Code)
	}
	request := httptest.NewRequest(http.MethodGet, "/api/history?limit=2", nil)
	request.AddCookie(browserCookie(t, d.Registry))
	response := httptest.NewRecorder()
	handler.ServeHTTP(response, request)
	if response.Code != http.StatusOK {
		t.Fatalf("status=%d body=%s", response.Code, response.Body.String())
	}
	var first struct {
		Items      []dashboardHistory `json:"items"`
		HasMore    bool               `json:"hasMore"`
		NextBefore int64              `json:"nextBefore"`
	}
	if err := json.Unmarshal(response.Body.Bytes(), &first); err != nil {
		t.Fatal(err)
	}
	if len(first.Items) != 2 || !first.HasMore || first.NextBefore != first.Items[1].ID {
		t.Fatalf("first page=%+v", first)
	}
	nextRequest := httptest.NewRequest(http.MethodGet, fmt.Sprintf("/api/history?limit=2&before=%d", first.NextBefore), nil)
	nextRequest.AddCookie(browserCookie(t, d.Registry))
	nextResponse := httptest.NewRecorder()
	handler.ServeHTTP(nextResponse, nextRequest)
	if nextResponse.Code != http.StatusOK || strings.Contains(nextResponse.Body.String(), fmt.Sprintf(`"id":%d`, first.Items[1].ID)) {
		t.Fatalf("second page status=%d body=%s", nextResponse.Code, nextResponse.Body.String())
	}
	filteredRequest := httptest.NewRequest(http.MethodGet, "/api/history?limit=25&q=message+3&kind=sent", nil)
	filteredRequest.AddCookie(browserCookie(t, d.Registry))
	filteredResponse := httptest.NewRecorder()
	handler.ServeHTTP(filteredResponse, filteredRequest)
	if filteredResponse.Code != http.StatusOK || !strings.Contains(filteredResponse.Body.String(), "message 3") || strings.Contains(filteredResponse.Body.String(), "message 2") {
		t.Fatalf("filtered status=%d body=%s", filteredResponse.Code, filteredResponse.Body.String())
	}
}

func TestDashboardStateReadsPersistedCatalogStatus(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	d, registry, _, from, _ := daemonFixture(t)
	if err := registry.SaveRuntimeState(from.ID, surface.TurnObservation{Status: surface.StatusIdle}); err != nil {
		t.Fatal(err)
	}
	from.Status = surface.StatusBusy
	from.LastActive = time.Now()
	if _, _, err := registry.RecordCatalogSession(registrypkg.CatalogSessionState{Session: from, Project: []byte(`{}`), Checkout: []byte(`{}`), ObservedAt: time.Now().UTC(), ProjectionFingerprint: `{}`}, registrypkg.CatalogEvent{DedupeKey: "session.upserted:" + from.ID, Type: "session.upserted", EntityID: from.ID, Payload: []byte(`{}`)}); err != nil {
		t.Fatal(err)
	}

	state := readDashboardState(t, dashboardRouter(d))
	for _, session := range state.Sessions {
		if session.ID == from.ID {
			if session.Status != surface.StatusBusy {
				t.Fatalf("dashboard status=%s, want live status %s", session.Status, surface.StatusBusy)
			}
			return
		}
	}
	t.Fatal("live session missing from dashboard state")
}

func TestChangingTheCodexWindowRepublishesPresence(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	if err := dashconfig.Save(dashconfig.Config{CodexRecentHours: 5}); err != nil {
		t.Fatal(err)
	}
	r, err := registrypkg.Open(filepath.Join(t.TempDir(), "registry.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { r.Close() })
	session := surface.Session{ID: "019f004a-0000-7000-8000-0000000000c1", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusIdle, Source: "vscode", Transport: "desktop", LastActive: time.Now().Add(-3 * time.Hour)}
	projection := `{"id":"` + session.ID + `","surface":"codex","status":"idle","current":true,"currentReason":"recent"}`
	if _, _, err := r.RecordCatalogSession(registrypkg.CatalogSessionState{Session: session, Project: []byte(`{}`), Checkout: []byte(`{}`), ObservedAt: time.Now().UTC(), ProjectionFingerprint: projection}, registrypkg.CatalogEvent{DedupeKey: "session.upserted:" + session.ID, Type: "session.upserted", EntityID: session.ID, Payload: []byte(`{"session":` + projection + `}`)}); err != nil {
		t.Fatal(err)
	}
	d := newTestDaemon(t, r, []surface.Surface{&codexsurface.Codex{}})
	handler := dashboardRouter(d)
	if response := serveDashboardRequest(handler, http.MethodPost, "/api/settings", `{"action":"dashboard-config","codexRecentHours":1}`); response.Code != http.StatusOK {
		t.Fatalf("settings status=%d body=%s", response.Code, response.Body.String())
	}
	page, err := r.CatalogSnapshotPage(registrypkg.CatalogPageRequest{Scope: "current", Limit: 10, Now: time.Now()})
	if err != nil || len(page.Sessions) != 0 {
		t.Fatalf("current page after narrowing the window=%+v err=%v", page.Sessions, err)
	}
	for _, listed := range readDashboardState(t, handler).Sessions {
		if listed.ID == session.ID && (listed.Current || listed.CurrentReason != "") {
			t.Fatalf("snapshot still current after narrowing the window: %+v", listed)
		}
	}
}

func browserCookie(t testing.TB, store *registrypkg.Registry) *http.Cookie {
	t.Helper()
	cookie, err := signInBrowser(store)
	if err != nil {
		t.Fatal(err)
	}
	return cookie
}

func signInBrowser(store *registrypkg.Registry) (*http.Cookie, error) {
	pairing, err := store.CreateDevicePairing("Test browser", registrypkg.BrowserScopes, time.Minute)
	if err != nil {
		return nil, err
	}
	_, token, err := store.CompleteBrowserPairing(pairing.Secret)
	if err != nil {
		return nil, err
	}
	return &http.Cookie{Name: dashboardCookieName, Value: token}, nil
}

// signInWithLoginLink signs a browser in with a login link the person's paired
// device asked for, and the browser opens it.
func signInWithLoginLink(t *testing.T, d *Daemon, handler http.Handler) *http.Cookie {
	t.Helper()
	link := createTestLoginLink(t, d, handler)
	login := httptest.NewRecorder()
	handler.ServeHTTP(login, httptest.NewRequest(http.MethodGet, link.RequestURI(), nil))
	if login.Code != http.StatusFound || login.Header().Get("Location") != "/" || len(login.Result().Cookies()) != 1 {
		t.Fatalf("login status=%d location=%q cookies=%d", login.Code, login.Header().Get("Location"), len(login.Result().Cookies()))
	}
	cookie := login.Result().Cookies()[0]
	if !cookie.HttpOnly || cookie.SameSite != http.SameSiteStrictMode || cookie.MaxAge != dashboardCookieMaxAge || cookie.Value == dashboardTestToken {
		t.Fatalf("browser cookie = %+v", cookie)
	}
	return cookie
}

func createTestLoginLink(t *testing.T, d *Daemon, handler http.Handler) *url.URL {
	t.Helper()
	request := httptest.NewRequest(http.MethodPost, "/api/v1/dashboard/login-links", strings.NewReader(`{}`))
	request.Header.Set("Authorization", "Bearer "+deviceToken(t, d.Registry, "Laptop", "read", "control", "settings"))
	response := httptest.NewRecorder()
	handler.ServeHTTP(response, request)
	var link struct {
		URL string `json:"url"`
	}
	if response.Code != http.StatusOK || json.Unmarshal(response.Body.Bytes(), &link) != nil {
		t.Fatalf("login link status=%d body=%s", response.Code, response.Body.String())
	}
	parsed, err := url.Parse(link.URL)
	if err != nil || parsed.Query().Get("login") == "" || strings.Contains(link.URL, dashboardTestToken) {
		t.Fatalf("login link = %q", link.URL)
	}
	return parsed
}

func TestALoginLinkSignsInOneBrowserOnce(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	d, store, _, _, _ := daemonFixture(t)
	handler := d.dashboardHandler(&dashboardServer{token: dashboardTestToken})
	link := createTestLoginLink(t, d, handler)
	first := httptest.NewRecorder()
	handler.ServeHTTP(first, httptest.NewRequest(http.MethodGet, link.RequestURI(), nil))
	if first.Code != http.StatusFound || len(first.Result().Cookies()) != 1 {
		t.Fatalf("first use status=%d cookies=%d", first.Code, len(first.Result().Cookies()))
	}
	again := httptest.NewRecorder()
	handler.ServeHTTP(again, httptest.NewRequest(http.MethodGet, link.RequestURI(), nil))
	if again.Code != http.StatusUnauthorized || len(again.Result().Cookies()) != 0 {
		t.Fatalf("second use status=%d cookies=%d", again.Code, len(again.Result().Cookies()))
	}
	token := httptest.NewRecorder()
	handler.ServeHTTP(token, httptest.NewRequest(http.MethodGet, "/?token="+dashboardTestToken, nil))
	if token.Code != http.StatusUnauthorized || len(token.Result().Cookies()) != 0 {
		t.Fatalf("dashboard token in the URL: status=%d cookies=%d", token.Code, len(token.Result().Cookies()))
	}
	hostPairing, err := store.CreateDevicePairing("peer", []string{"read", "control", registrypkg.HostScope}, time.Minute)
	if err != nil {
		t.Fatal(err)
	}
	host := httptest.NewRecorder()
	handler.ServeHTTP(host, httptest.NewRequest(http.MethodGet, "/?login="+url.QueryEscape(hostPairing.Secret), nil))
	if host.Code != http.StatusUnauthorized || len(host.Result().Cookies()) != 0 {
		t.Fatalf("host pairing signed a browser in: status=%d", host.Code)
	}
}

func TestRevokingABrowserSignsOutThatBrowserAlone(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	d, store, _, _, _ := daemonFixture(t)
	handler := d.dashboardHandler(&dashboardServer{token: dashboardTestToken})
	phone, laptop := signInWithLoginLink(t, d, handler), signInWithLoginLink(t, d, handler)
	devices, err := store.ListDevices(false)
	if err != nil {
		t.Fatal(err)
	}
	browsers := slices.DeleteFunc(devices, func(device registrypkg.Device) bool { return !device.Browser })
	if len(browsers) != 2 {
		t.Fatalf("browsers = %+v, want one per browser", browsers)
	}
	phoneDevice, err := store.AuthenticateDevice(phone.Value, "")
	if err != nil {
		t.Fatal(err)
	}
	if err := store.RevokeDevice(phoneDevice.ID); err != nil {
		t.Fatal(err)
	}
	for _, check := range []struct {
		browser string
		cookie  *http.Cookie
		want    int
	}{{"revoked phone", phone, http.StatusUnauthorized}, {"laptop", laptop, http.StatusOK}} {
		request := httptest.NewRequest(http.MethodGet, "/api/state", nil)
		request.AddCookie(check.cookie)
		response := httptest.NewRecorder()
		handler.ServeHTTP(response, request)
		if response.Code != check.want {
			t.Fatalf("state for the %s = %d, want %d", check.browser, response.Code, check.want)
		}
	}
}

func TestDashboardHistoryNamesTheQueuedOperation(t *testing.T) {
	d, registry, _, _, to := daemonFixture(t)
	if _, err := registry.QueueCompact(to.ID); err != nil {
		t.Fatal(err)
	}
	handler := dashboardRouter(d)
	request := httptest.NewRequest(http.MethodGet, "/api/history?limit=5", nil)
	request.AddCookie(browserCookie(t, d.Registry))
	response := httptest.NewRecorder()
	handler.ServeHTTP(response, request)
	var page struct {
		Items []dashboardHistory `json:"items"`
	}
	if err := json.Unmarshal(response.Body.Bytes(), &page); err != nil || response.Code != http.StatusOK {
		t.Fatalf("status=%d body=%s err=%v", response.Code, response.Body.String(), err)
	}
	if len(page.Items) != 1 || page.Items[0].Kind != "queued" || page.Items[0].Operation != registrypkg.QueueOperationCompact {
		t.Fatalf("history=%+v", page.Items)
	}
}
