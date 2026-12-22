package daemon

import (
	"bufio"
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/zm2231/agenthail/internal/claudehost"
	"github.com/zm2231/agenthail/internal/claudehost/claudehosttest"
	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/claudesurface"
	"github.com/zm2231/agenthail/internal/surface/claudesurface/claudetest"
	"github.com/zm2231/agenthail/internal/testkit"
)

type streamedItem struct {
	Kind    string                `json:"kind"`
	Body    string                `json:"body"`
	Context *surface.ContextUsage `json:"context"`
}

// openSessionStream follows a session's stream until the returned close.
func openSessionStream(t *testing.T, server, token, id string) (<-chan streamedItem, func()) {
	t.Helper()
	ctx, cancel := context.WithCancel(context.Background())
	request, err := http.NewRequestWithContext(ctx, http.MethodGet, server+"/api/v1/session-stream?id="+url.QueryEscape(id), nil)
	if err != nil {
		t.Fatal(err)
	}
	request.Header.Set("Authorization", "Bearer "+token)
	response, err := http.DefaultClient.Do(request)
	if err != nil {
		t.Fatal(err)
	}
	if response.StatusCode != http.StatusOK {
		t.Fatalf("stream status=%d", response.StatusCode)
	}
	items := make(chan streamedItem, 256)
	done := make(chan struct{})
	go func() {
		defer close(done)
		defer response.Body.Close()
		lines := bufio.NewScanner(response.Body)
		lines.Buffer(nil, 4<<20)
		for lines.Scan() {
			data, ok := strings.CutPrefix(lines.Text(), "data: ")
			var event struct {
				Data streamedItem `json:"data"`
			}
			if ok && json.Unmarshal([]byte(data), &event) == nil {
				items <- event.Data
			}
		}
	}()
	var closed bool
	stop := func() {
		if !closed {
			closed = true
			cancel()
			<-done
		}
	}
	t.Cleanup(stop)
	return items, stop
}

// streamedUntil returns the context figures streamed up to the item that
// satisfies found.
func streamedUntil(t *testing.T, items <-chan streamedItem, what string, found func(streamedItem) bool) []surface.ContextUsage {
	t.Helper()
	var figures []surface.ContextUsage
	deadline := time.After(15 * time.Second)
	for {
		select {
		case item := <-items:
			if item.Context != nil {
				figures = append(figures, *item.Context)
			}
			if found(item) {
				return figures
			}
		case <-deadline:
			t.Fatalf("%s did not reach the stream; context figures=%+v", what, figures)
		}
	}
}

func usedTokens(figures []surface.ContextUsage) []int64 {
	used := []int64{}
	for _, figure := range figures {
		used = append(used, figure.UsedTokens)
	}
	return used
}

func readContextMetadata(t *testing.T, server, token, id string) surface.ContextUsage {
	t.Helper()
	request, err := http.NewRequest(http.MethodGet, server+"/api/v1/session-metadata?id="+url.QueryEscape(id), nil)
	if err != nil {
		t.Fatal(err)
	}
	request.Header.Set("Authorization", "Bearer "+token)
	response, err := http.DefaultClient.Do(request)
	if err != nil {
		t.Fatal(err)
	}
	defer response.Body.Close()
	var metadata struct {
		Context *surface.ContextUsage `json:"context"`
	}
	if err := json.NewDecoder(response.Body).Decode(&metadata); err != nil || metadata.Context == nil {
		t.Fatalf("metadata status=%d context=%v err=%v", response.StatusCode, metadata.Context, err)
	}
	return *metadata.Context
}

func TestAnOpenClaudeChatStreamsItsContextFigure(t *testing.T) {
	const conversation = "conversation-context"
	record := func(d *Daemon) string {
		fixture := claudetest.New(t)
		path := filepath.Join(fixture.Home, ".claude", "projects", "fixture-project", conversation+".jsonl")
		if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
			t.Fatal(err)
		}
		testkit.AppendLines(t, path, `{"type":"user","uuid":"turn","timestamp":"2026-10-01T09:00:00Z","message":{"role":"user","content":"a long task"}}`)
		session := surface.Session{ID: conversation, Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Status: surface.StatusBusy, Transcript: path, Cwd: fixture.Home}
		if err := d.Registry.RecordObservedSession(session); err != nil {
			t.Fatal(err)
		}
		d.Surfaces = append(d.Surfaces, claudesurface.NewClaude(nil, fixture.Home))
		return path
	}
	for _, test := range []struct {
		name string
		open func(t *testing.T) (server, id, path string)
	}{
		{"on this computer", func(t *testing.T) (string, string, string) {
			t.Setenv("CLAUDE_CONFIG_DIR", "")
			d, _, _, _, _ := daemonFixture(t)
			path := record(d)
			server := httptest.NewServer(d.dashboardHandler(&dashboardServer{token: dashboardTestToken}))
			t.Cleanup(server.Close)
			return server.URL, conversation, path
		}},
		{"on a paired computer", func(t *testing.T) (string, string, string) {
			t.Setenv("CLAUDE_CONFIG_DIR", "")
			local, remote, paired := pairedFederation(t)
			path := record(remote.daemon)
			server := httptest.NewServer(local.handler)
			t.Cleanup(server.Close)
			return server.URL, hosts.Qualify(paired.ID, conversation), path
		}},
	} {
		t.Run(test.name, func(t *testing.T) {
			server, id, path := test.open(t)
			reply := func(second int, text string, cached int, extra string) string {
				return fmt.Sprintf(`{"type":"assistant","uuid":"%s","timestamp":"2026-10-01T09:00:%02dZ"%s,"message":{"id":"m-%s","model":"claude-opus-5-5","content":[{"type":"text","text":"%s"}],"usage":{"input_tokens":10,"cache_creation_input_tokens":0,"cache_read_input_tokens":%d,"output_tokens":5}}}`, text, second, extra, text, text, cached)
			}
			figure := func(used int64) func(streamedItem) bool {
				return func(item streamedItem) bool { return item.Context != nil && item.Context.UsedTokens == used }
			}
			expect := func(items <-chan streamedItem, used int64) {
				t.Helper()
				figures := streamedUntil(t, items, fmt.Sprintf("the %d figure", used), figure(used))
				if got := usedTokens(figures); !slices.Equal(got, []int64{used}) {
					t.Fatalf("streamed figures=%v, want only %d", got, used)
				}
				if metadata := readContextMetadata(t, server, dashboardTestToken, id); !metadata.SameFigures(figures[0]) {
					t.Fatalf("streamed figure=%+v, session metadata=%+v", figures[0], metadata)
				}
			}

			items, stop := openSessionStream(t, server, dashboardTestToken, id)
			testkit.AppendLines(t, path, reply(1, "first", 149990, ""))
			expect(items, 150000)
			testkit.AppendLines(t, path, reply(2, "side", 8990, `,"isSidechain":true`))
			testkit.AppendLines(t, path, reply(3, "same-usage", 149990, ""))
			testkit.AppendLines(t, path, reply(4, "second", 389990, ""))
			expect(items, 390000)
			testkit.AppendLines(t, path, `{"type":"system","subtype":"compact_boundary","uuid":"boundary","timestamp":"2026-10-01T09:00:05Z","compactMetadata":{"trigger":"auto","preTokens":391415,"postTokens":14799}}`)
			expect(items, 14799)
			stop()

			items, _ = openSessionStream(t, server, dashboardTestToken, id)
			testkit.AppendLines(t, path, `{"type":"user","uuid":"note","timestamp":"2026-10-01T09:00:06Z","message":{"role":"user","content":"nothing measured"}}`)
			streamedUntil(t, items, "the next message", func(item streamedItem) bool { return item.Body == "nothing measured" })
			testkit.AppendLines(t, path, reply(7, "after", 49990, ""))
			expect(items, 50000)
		})
	}
}

func TestAnOpenHostedClaudeChatStreamsTheWindowClaudeReportsAfterItsTurn(t *testing.T) {
	fixture := claudehosttest.New(t, "")
	client := fixture.Start(t)
	id := uuid.NewString()
	fixture.Open(t, client, id)
	claude := claudesurface.NewClaude(nil, fixture.Home)
	r := hostRegistry(t)
	if err := r.RecordObservedSession(hostedSession(t, claude, id)); err != nil {
		t.Fatal(err)
	}
	d := newTestDaemon(t, r, []surface.Surface{claude})
	d.SetClaudeHost(fixture.Manager(t, "test"))
	server, _ := serveTestDaemon(t, d)
	send := func(text string) {
		t.Helper()
		if _, err := client.Send(context.Background(), claudehost.SendRequest{SessionID: id, UUID: uuid.NewString(), Text: text, Origin: &claudehost.Origin{Kind: "human"}}); err != nil {
			t.Fatal(err)
		}
	}
	items, _ := openSessionStream(t, server.URL, e2eToken, id)
	send("build it")
	streamedUntil(t, items, "the window Claude reported", func(item streamedItem) bool {
		return item.Context != nil && item.Context.UsedTokens == 1000 && item.Context.ContextWindow == 1_000_000 && item.Context.AutoCompact != nil
	})
	send("/compact")
	streamedUntil(t, items, "the compacted figure", func(item streamedItem) bool {
		return item.Context != nil && item.Context.UsedTokens == 100 && item.Context.CompactionCount == 1 && item.Context.ContextWindow == 1_000_000
	})
}

func TestAChatOnARetiringHostStreamsAChangeToWhenClaudeCompactsIt(t *testing.T) {
	fixture := claudehosttest.New(t, "")
	ctx := context.Background()
	client, err := fixture.Manager(t, "1.0.0").Ensure(ctx)
	if err != nil {
		t.Fatal(err)
	}
	id := uuid.NewString()
	fixture.Open(t, client, id)
	claude := claudesurface.NewClaude(nil, fixture.Home)
	r := hostRegistry(t)
	if err := r.RecordObservedSession(hostedSession(t, claude, id)); err != nil {
		t.Fatal(err)
	}
	if _, err := client.Send(ctx, claudehost.SendRequest{SessionID: id, UUID: uuid.NewString(), Text: "BACKGROUND 60000", Origin: &claudehost.Origin{Kind: "human"}}); err != nil {
		t.Fatal(err)
	}
	testkit.Eventually(t, "the turn to end", 15*time.Second, func() bool { return len(fixture.Turns(t, id)) == 1 })
	if client, err = fixture.Manager(t, "1.1.0").Ensure(ctx); err != nil {
		t.Fatal(err)
	}
	retiring := client.Retiring()
	if len(retiring) != 1 {
		t.Fatalf("retiring hosts=%v, want the old one", retiring)
	}
	d := newTestDaemon(t, r, []surface.Surface{claude})
	server := httptest.NewServer(d.dashboardHandler(&dashboardServer{token: dashboardTestToken}))
	t.Cleanup(server.Close)
	// Only a pass the retiring host's events ask for reads the host again.
	following, stop := context.WithCancel(ctx)
	var running sync.WaitGroup
	running.Go(func() { d.watchRetiringClaudeHost(following, retiring[0]) })
	running.Go(func() {
		for {
			select {
			case <-following.Done():
				return
			case <-d.catalogNudge:
				d.discoverCatalog(following)
			}
		}
	})
	t.Cleanup(func() {
		stop()
		running.Wait()
	})
	items, _ := openSessionStream(t, server.URL, dashboardTestToken, id)
	testkit.Eventually(t, "the chat's figure with autocompact on", 15*time.Second, func() bool {
		usage := readContextMetadata(t, server.URL, dashboardTestToken, id)
		return usage.AutoCompact != nil && usage.AutoCompact.Enabled
	})
	if _, err := client.SetAutoCompact(ctx, id, false); err != nil {
		t.Fatal(err)
	}
	streamedUntil(t, items, "autocompact turned off", func(item streamedItem) bool {
		return item.Context != nil && item.Context.AutoCompact != nil && !item.Context.AutoCompact.Enabled
	})
}
