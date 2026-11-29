package daemon

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/signin"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/claudesurface"
	"github.com/zm2231/agenthail/internal/surface/claudesurface/claudetest"
	"github.com/zm2231/agenthail/internal/surface/transcript"
)

type heldCatchUpClaude struct {
	*claudesurface.Claude
	gate chan struct{}
}

func (c *heldCatchUpClaude) TranscriptItems(ctx context.Context, session *surface.Session, request surface.TranscriptItemsRequest) (*surface.TranscriptItemsResult, error) {
	select {
	case <-c.gate:
	case <-ctx.Done():
		return nil, ctx.Err()
	}
	return c.Claude.TranscriptItems(ctx, session, request)
}

func TestASeededSessionsPageAnswersFromTheJournalWhileItCatchesUp(t *testing.T) {
	previousGrace := sessionPageHandoffGrace
	sessionPageHandoffGrace = 10 * time.Millisecond
	t.Cleanup(func() { sessionPageHandoffGrace = previousGrace })
	t.Setenv("CLAUDE_CONFIG_DIR", "")
	d, r, _, _, _ := daemonFixture(t)
	t.Cleanup(d.sources.shutdown)
	fixture := claudetest.New(t)
	const conversation = "page-catching-up"
	path := filepath.Join(fixture.Home, ".claude", "projects", "fixture-project", conversation+".jsonl")
	if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(claudeTurns(conversation, 1, 2)), 0600); err != nil {
		t.Fatal(err)
	}
	session := surface.Session{ID: conversation, Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Status: surface.StatusIdle, Transcript: path, Cwd: fixture.Home}
	if err := r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	adapter := &heldCatchUpClaude{Claude: claudesurface.NewClaude(signin.Fixed{Browser: signin.Chrome}, fixture.Home), gate: make(chan struct{})}
	d.Surfaces = []surface.Surface{adapter}
	handler := dashboardRouter(d)
	if got := readDashboardExchanges(t, handler, conversation, ""); len(got) != 2 {
		t.Fatalf("first page exchanges=%+v", got)
	}
	waitForNoSources(t, d)
	appendToFile(t, path, claudeTurns(conversation, 3, 5))
	started := time.Now()
	request := httptest.NewRequest(http.MethodGet, "/api/session?id="+conversation+"&timeline=1", nil)
	addBrowserCookie(handler, request)
	response := httptest.NewRecorder()
	handler.ServeHTTP(response, request)
	var page timelinePage
	if err := json.Unmarshal(response.Body.Bytes(), &page); err != nil || response.Code != http.StatusOK {
		t.Fatalf("status=%d err=%v body=%s", response.Code, err, response.Body.String())
	}
	if elapsed := time.Since(started); elapsed > sessionPageCatchUpWait/2 {
		t.Fatalf("the page took %v; a seeded journal answers without waiting for catch-up", elapsed)
	}
	if !page.CatchingUp || len(page.exchanges(t)) != 2 || page.JournalSeq == 0 {
		t.Fatalf("page while catching up: catchingUp=%v exchanges=%d journalSeq=%d", page.CatchingUp, len(page.exchanges(t)), page.JournalSeq)
	}
	close(adapter.gate)
	if got := readDashboardExchanges(t, handler, conversation, "&wait=1"); len(got) != 5 || got[4].Assistant != "answer 5" {
		t.Fatalf("page that waits after catch-up: %+v, want answers 1-5", got)
	}
}

func TestAPageThatWaitsSaysItIsBehindWhenCatchUpOutlastsTheWait(t *testing.T) {
	previousGrace := sessionPageHandoffGrace
	sessionPageHandoffGrace = 10 * time.Millisecond
	t.Cleanup(func() { sessionPageHandoffGrace = previousGrace })
	t.Setenv("CLAUDE_CONFIG_DIR", "")
	d, r, _, _, _ := daemonFixture(t)
	t.Cleanup(d.sources.shutdown)
	fixture := claudetest.New(t)
	const conversation = "page-wait-behind"
	path := filepath.Join(fixture.Home, ".claude", "projects", "fixture-project", conversation+".jsonl")
	if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(claudeTurns(conversation, 1, 2)), 0600); err != nil {
		t.Fatal(err)
	}
	session := surface.Session{ID: conversation, Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Status: surface.StatusIdle, Transcript: path, Cwd: fixture.Home}
	if err := r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	adapter := &heldCatchUpClaude{Claude: claudesurface.NewClaude(signin.Fixed{Browser: signin.Chrome}, fixture.Home), gate: make(chan struct{})}
	d.Surfaces = []surface.Surface{adapter}
	handler := dashboardRouter(d)
	if got := readDashboardExchanges(t, handler, conversation, ""); len(got) != 2 {
		t.Fatalf("first page exchanges=%+v", got)
	}
	waitForNoSources(t, d)
	appendToFile(t, path, claudeTurns(conversation, 3, 5))
	t.Cleanup(func() { close(adapter.gate) })

	request := httptest.NewRequest(http.MethodGet, "/api/session?id="+conversation+"&timeline=1&wait=1", nil)
	addBrowserCookie(handler, request)
	response := httptest.NewRecorder()
	handler.ServeHTTP(response, request)
	var page struct {
		timelinePage
		Warning string `json:"warning"`
	}
	if err := json.Unmarshal(response.Body.Bytes(), &page); err != nil || response.Code != http.StatusOK {
		t.Fatalf("status=%d err=%v body=%s", response.Code, err, response.Body.String())
	}
	if !page.CatchingUp || page.Warning == "" || len(page.exchanges(t)) != 2 {
		t.Fatalf("page after the wait ran out: catchingUp=%v warning=%q exchanges=%d; want the journal's 2 exchanges marked as behind", page.CatchingUp, page.Warning, len(page.exchanges(t)))
	}

	read, err := d.mcpReadBack(context.Background(), &session, "", 5)
	if err != nil {
		t.Fatal(err)
	}
	if warning, _ := read.(map[string]any)["warning"].(string); warning == "" {
		t.Fatalf("agenthail_read of a page still catching up: %+v, want a warning", read)
	}
}

// slowFollowClaude stalls its stream on the first item of question 3, as a
// stream still reading a long backlog does.
type slowFollowClaude struct {
	*claudesurface.Claude
	stalled chan struct{}
	gate    chan struct{}
}

func (c *slowFollowClaude) Stream(ctx context.Context, session *surface.Session, uuid string, onEvent func(surface.StreamEvent), timeout time.Duration) error {
	return c.Claude.Stream(ctx, session, uuid, func(event surface.StreamEvent) {
		if event.Text == "question 3" {
			close(c.stalled)
			select {
			case <-c.gate:
			case <-ctx.Done():
			}
		}
		onEvent(event)
	}, timeout)
}

func TestAPageThatWaitsOnARunningSourceSaysItIsBehindUntilTheSourceReadsTheTranscript(t *testing.T) {
	previousWait := sessionPageCatchUpWait
	sessionPageCatchUpWait = 300 * time.Millisecond
	t.Cleanup(func() { sessionPageCatchUpWait = previousWait })
	t.Setenv("CLAUDE_CONFIG_DIR", "")
	d, r, _, _, _ := daemonFixture(t)
	t.Cleanup(d.sources.shutdown)
	fixture := claudetest.New(t)
	const conversation = "page-running-behind"
	path := filepath.Join(fixture.Home, ".claude", "projects", "fixture-project", conversation+".jsonl")
	if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(claudeTurns(conversation, 1, 2)), 0600); err != nil {
		t.Fatal(err)
	}
	session := surface.Session{ID: conversation, Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Status: surface.StatusIdle, Transcript: path, Cwd: fixture.Home}
	if err := r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	adapter := &slowFollowClaude{Claude: claudesurface.NewClaude(signin.Fixed{Browser: signin.Chrome}, fixture.Home), stalled: make(chan struct{}), gate: make(chan struct{})}
	d.Surfaces = []surface.Surface{adapter}
	release, err := d.sources.hold(&session, adapter, "running")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(release)
	handler := dashboardRouter(d)
	if got := readDashboardExchanges(t, handler, conversation, "&wait=1"); len(got) != 2 {
		t.Fatalf("first page exchanges=%+v", got)
	}
	appendToFile(t, path, claudeTurns(conversation, 3, 5))
	select {
	case <-adapter.stalled:
	case <-time.After(10 * time.Second):
		t.Fatal("the running source never read the appended turns")
	}

	read := func() (page struct {
		timelinePage
		Warning string `json:"warning"`
	}) {
		t.Helper()
		request := httptest.NewRequest(http.MethodGet, "/api/session?id="+conversation+"&timeline=1&wait=1", nil)
		addBrowserCookie(handler, request)
		response := httptest.NewRecorder()
		handler.ServeHTTP(response, request)
		if err := json.Unmarshal(response.Body.Bytes(), &page); err != nil || response.Code != http.StatusOK {
			t.Fatalf("status=%d err=%v body=%s", response.Code, err, response.Body.String())
		}
		return page
	}
	if page := read(); !page.CatchingUp || page.Warning == "" {
		t.Fatalf("page while the source is still reading: catchingUp=%v warning=%q exchanges=%d; want it marked as behind", page.CatchingUp, page.Warning, len(page.exchanges(t)))
	}
	close(adapter.gate)
	page := read()
	if got := page.exchanges(t); page.CatchingUp || page.Warning != "" || len(got) != 5 {
		t.Fatalf("page once the source read everything: catchingUp=%v warning=%q exchanges=%d, want all 5 and current", page.CatchingUp, page.Warning, len(got))
	}
}

type movedTranscriptClaude struct {
	*claudesurface.Claude
	moved  string
	behind chan struct{}
	gate   chan struct{}
}

func (c *movedTranscriptClaude) Stream(ctx context.Context, session *surface.Session, uuid string, onEvent func(surface.StreamEvent), timeout time.Duration) error {
	if uuid != "" {
		return c.Claude.Stream(ctx, session, uuid, onEvent, timeout)
	}
	surface.ReportTranscriptRead(ctx, surface.TranscriptRead{Path: session.Transcript, Identity: session.TranscriptIdentity})
	close(c.behind)
	select {
	case <-c.gate:
	case <-ctx.Done():
		return ctx.Err()
	}
	info, err := os.Stat(c.moved)
	if err != nil {
		return err
	}
	surface.ReportTranscriptRead(ctx, surface.TranscriptRead{Path: c.moved, Identity: transcript.FileIdentity(info), Offset: info.Size()})
	<-ctx.Done()
	return ctx.Err()
}

func TestAPageThatWaitsIsCurrentOnceItsSourceReadsTheTranscriptItMovedTo(t *testing.T) {
	previousWait := sessionPageCatchUpWait
	sessionPageCatchUpWait = 5 * time.Second
	t.Cleanup(func() { sessionPageCatchUpWait = previousWait })
	t.Setenv("CLAUDE_CONFIG_DIR", "")
	d, r, _, _, _ := daemonFixture(t)
	t.Cleanup(d.sources.shutdown)
	fixture := claudetest.New(t)
	const conversation = "page-moved-transcript"
	dir := filepath.Join(fixture.Home, ".claude", "projects", "fixture-project")
	path := filepath.Join(dir, conversation+".jsonl")
	moved := filepath.Join(dir, conversation+"-continued.jsonl")
	if err := os.MkdirAll(dir, 0o700); err != nil {
		t.Fatal(err)
	}
	for _, file := range []string{path, moved} {
		if err := os.WriteFile(file, []byte(claudeTurns(conversation, 1, 2)), 0600); err != nil {
			t.Fatal(err)
		}
	}
	session := surface.Session{ID: conversation, Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Status: surface.StatusIdle, Transcript: path, Cwd: fixture.Home}
	if err := r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	adapter := &movedTranscriptClaude{Claude: claudesurface.NewClaude(signin.Fixed{Browser: signin.Chrome}, fixture.Home), moved: moved, behind: make(chan struct{}), gate: make(chan struct{})}
	d.Surfaces = []surface.Surface{adapter}
	release, err := d.sources.hold(&session, adapter, "running")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(release)
	select {
	case <-adapter.behind:
	case <-time.After(10 * time.Second):
		t.Fatal("the source never started following its transcript")
	}
	handler := dashboardRouter(d)
	time.AfterFunc(200*time.Millisecond, func() { close(adapter.gate) })
	started := time.Now()
	request := httptest.NewRequest(http.MethodGet, "/api/session?id="+conversation+"&timeline=1&wait=1", nil)
	addBrowserCookie(handler, request)
	response := httptest.NewRecorder()
	handler.ServeHTTP(response, request)
	var page struct {
		timelinePage
		Warning string `json:"warning"`
	}
	if err := json.Unmarshal(response.Body.Bytes(), &page); err != nil || response.Code != http.StatusOK {
		t.Fatalf("status=%d err=%v body=%s", response.Code, err, response.Body.String())
	}
	if elapsed := time.Since(started); page.CatchingUp || page.Warning != "" || elapsed > sessionPageCatchUpWait/2 {
		t.Fatalf("page after the source read the transcript it moved to: catchingUp=%v warning=%q after %v; want it current as soon as that read lands", page.CatchingUp, page.Warning, elapsed)
	}
}
