package daemon

import (
	"bytes"
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/claudesurface"
)

type longSend struct {
	name, tool, input string
	peer, body        string
}

func longSends(t *testing.T) []longSend {
	t.Helper()
	body := "Report line one\n" + strings.Repeat("all checks green. ", 2*sessionStreamBodyBytes/18)
	encode := func(fields map[string]any) string {
		data, err := json.Marshal(fields)
		if err != nil {
			t.Fatal(err)
		}
		return string(data)
	}
	heredoc := "agenthail send @lead - <<'EOF'\n" + body + "\nEOF"
	return []longSend{
		{"mcp target", "mcp__agenthail__agenthail_send", encode(map[string]any{"target": "@lead", "message": body}), "@lead", body},
		{"mcp project", "mcp__agenthail__agenthail_send", encode(map[string]any{"project": "agenthail", "message": body}), "agenthail coordinator", body},
		{"claude SendMessage", "SendMessage", encode(map[string]any{"to": "builder", "message": body}), "builder", body},
		{"cli in Bash", "Bash", encode(map[string]any{"command": heredoc, "description": "Report"}), "@lead", body},
		{"cli in Codex shell", "shell", encode(map[string]any{"command": []string{"bash", "-lc", heredoc}}), "@lead", body},
	}
}

func checkLongSendCard(t *testing.T, where string, item surface.TimelineItem, send longSend) {
	t.Helper()
	if item.Agent == nil || item.Agent.Direction != surface.AgentOut || item.Agent.Kind != surface.AgentKindSend || item.Agent.Peer != send.peer || item.Agent.Summary != "Report line one" {
		t.Fatalf("%s: the send reads as a raw tool row: truncated=%v agent=%+v", where, item.Truncated, item.Agent)
	}
	if !item.Truncated || len(item.Agent.Body) > sessionStreamBodyBytes || !strings.HasPrefix(send.body, item.Agent.Body) || len(item.Agent.Body) < sessionStreamBodyBytes/2 {
		t.Fatalf("%s: card body is %d bytes of a %d byte message, truncated=%v", where, len(item.Agent.Body), len(send.body), item.Truncated)
	}
}

func readLongSendBack(t *testing.T, d *Daemon, r *registry.Registry, sessionID, key string, send longSend) {
	t.Helper()
	page, err := d.readJournalPage(sessionID, 0, 10)
	if err != nil {
		t.Fatal(err)
	}
	var paged *surface.TimelineItem
	for index := range page.Items {
		if page.Items[index].Kind == "toolCall" {
			paged = &page.Items[index]
		}
	}
	if paged == nil {
		t.Fatalf("page read has no tool row: %+v", page.Items)
	}
	checkLongSendCard(t, "page read", *paged, send)

	entry, found, err := r.SessionJournalEntryByProviderKey(sessionID, key)
	if err != nil || !found {
		t.Fatalf("journal entry found=%v err=%v", found, err)
	}
	var wire bytes.Buffer
	stream := newSessionStreamWriter(&wire, sessionID, d.journalItemReader(sessionID), func(string, int, int) (registry.SessionJournalBodyView, bool, error) {
		return registry.SessionJournalBodyView{}, false, nil
	})
	if err := stream.write(entry); err != nil {
		t.Fatal(err)
	}
	var envelope sessionStreamEnvelope
	if err := json.Unmarshal([]byte(strings.TrimSpace(strings.SplitN(wire.String(), "data: ", 2)[1])), &envelope); err != nil || envelope.Item == nil {
		t.Fatalf("stream envelope=%+v err=%v", envelope, err)
	}
	checkLongSendCard(t, "live stream", *envelope.Item, send)

	mcp := mcpSession(t, mcpServer(t, d), issueMCPToken(t, d, surface.Session{ID: sessionID}))
	for name, args := range map[string]map[string]any{"mcp since": {"sessionId": sessionID, "since": 0}, "mcp page": {"sessionId": sessionID}} {
		read, refused := callMCP(t, mcp, "agenthail_read", args)
		items, _ := read["items"].([]any)
		var agent map[string]any
		for _, raw := range items {
			if item := raw.(map[string]any); item["kind"] == "toolCall" {
				agent, _ = item["agent"].(map[string]any)
			}
		}
		if refused || agent["direction"] != surface.AgentOut || agent["kind"] != surface.AgentKindSend || agent["peer"] != send.peer || agent["summary"] != "Report line one" || agent["body"] != nil {
			t.Fatalf("%s: agent=%v refused=%v read=%v", name, agent, refused, read)
		}
	}
}

func TestALongSendKeepsItsCardWhenTheJournalShortensItsInput(t *testing.T) {
	for _, send := range longSends(t) {
		t.Run(send.name, func(t *testing.T) {
			d, r, fake, from, _ := daemonFixture(t)
			source := &sessionSource{ctx: context.Background(), manager: newTestSourceManager(t, r), session: from, adapter: fake, epoch: "test", followers: map[uint64]chan struct{}{}}
			const key = "timeline:send-1"
			event := surface.StreamEvent{ID: "send-1", ProviderKey: key, Operation: "upsert", Final: true, Kind: "toolCall", Title: send.tool, CallID: "call-1", Text: send.input}
			source.append(event)
			readLongSendBack(t, d, r, from.ID, key, send)
		})
	}
}

func TestALongSendKeepsItsCardWhenItsStreamedInputGrowsPastTheRow(t *testing.T) {
	send := longSends(t)[0]
	d, r, fake, from, _ := daemonFixture(t)
	source := &sessionSource{ctx: context.Background(), manager: newTestSourceManager(t, r), session: from, adapter: fake, epoch: "test", followers: map[uint64]chan struct{}{}}
	const key = "timeline:send-1"
	first := send.input[:len(send.input)*3/4]
	if len(first) <= sessionStreamBodyBytes {
		t.Fatalf("first part is %d bytes; it must already pass the row", len(first))
	}
	source.append(surface.StreamEvent{ID: "send-1", ProviderKey: key, Version: 1, Operation: "upsert", Kind: "toolCall", Title: send.tool, Text: first})
	source.append(surface.StreamEvent{ID: "send-1", ProviderKey: key, Version: 2, Operation: "upsert", Final: true, Kind: "toolCall", Title: send.tool, Text: send.input})
	readLongSendBack(t, d, r, from.ID, key, send)
}

func longSendTranscript(t *testing.T, path string, send longSend) {
	t.Helper()
	var input map[string]any
	if err := json.Unmarshal([]byte(send.input), &input); err != nil {
		t.Fatal(err)
	}
	record, err := json.Marshal(map[string]any{"type": "assistant", "timestamp": "2026-11-30T10:01:00Z", "message": map[string]any{"id": "m1", "content": []map[string]any{{"type": "tool_use", "id": "call-1", "name": send.tool, "input": input}}}})
	if err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(`{"type":"user","timestamp":"2026-11-30T10:00:00Z","message":{"content":"report"}}`+"\n"+string(record)+"\n"), 0o600); err != nil {
		t.Fatal(err)
	}
}

func transcriptCutSend(t *testing.T, send longSend) surface.TimelineItem {
	t.Helper()
	path := filepath.Join(t.TempDir(), "session.jsonl")
	longSendTranscript(t, path, send)
	read, err := claudesurface.NewClaude(nil, t.TempDir()).ReadSession(context.Background(), &surface.Session{Transcript: path, Status: surface.StatusIdle}, surface.SessionReadRequest{Limit: 5})
	if err != nil {
		t.Fatal(err)
	}
	for _, item := range read.Items {
		if item.Kind == "toolCall" && item.ID != "" {
			if !item.Truncated {
				t.Fatalf("transcript read kept %d bytes of tool input whole", len(item.Text))
			}
			return item
		}
	}
	t.Fatalf("transcript read has no tool row: %+v", read.Items)
	return surface.TimelineItem{}
}

func TestALongSendReadFromTheTranscriptKeepsItsCardOnceJournaled(t *testing.T) {
	for _, send := range longSends(t)[:4] {
		t.Run(send.name, func(t *testing.T) {
			d, r, fake, from, _ := daemonFixture(t)
			source := &sessionSource{ctx: context.Background(), manager: newTestSourceManager(t, r), session: from, adapter: fake, epoch: "test", followers: map[uint64]chan struct{}{}}
			cut := transcriptCutSend(t, send)
			if err := source.appendSeedItems([]surface.TimelineItem{cut}); err != nil {
				t.Fatal(err)
			}
			readLongSendBack(t, d, r, from.ID, "timeline:"+cut.ID, send)
		})
	}
}

func TestARowNoLongerASendLosesItsCard(t *testing.T) {
	send := longSends(t)[0]
	readTool := func(t *testing.T, d *Daemon, sessionID string) surface.TimelineItem {
		t.Helper()
		page, err := d.readJournalPage(sessionID, 0, 10)
		if err != nil {
			t.Fatal(err)
		}
		for _, item := range page.Items {
			if item.Kind == "toolCall" {
				return item
			}
		}
		t.Fatalf("no tool row in %+v", page.Items)
		return surface.TimelineItem{}
	}
	t.Run("catch-up rewrites a row it cut", func(t *testing.T) {
		d, r, fake, from, _ := daemonFixture(t)
		source := &sessionSource{ctx: context.Background(), manager: newTestSourceManager(t, r), session: from, adapter: fake, epoch: "test", followers: map[uint64]chan struct{}{}}
		cut := transcriptCutSend(t, send)
		if err := source.appendSeedItems([]surface.TimelineItem{cut}); err != nil {
			t.Fatal(err)
		}
		cut.Title, cut.Agent = "Read", nil
		if err := source.appendSeedItems([]surface.TimelineItem{cut}); err != nil {
			t.Fatal(err)
		}
		if item := readTool(t, d, from.ID); item.Title != "Read" || item.Agent != nil {
			t.Fatalf("title=%q agent=%+v", item.Title, item.Agent)
		}
	})
	t.Run("catch-up retitles a row the journal cut", func(t *testing.T) {
		d, r, fake, from, _ := daemonFixture(t)
		source := &sessionSource{ctx: context.Background(), manager: newTestSourceManager(t, r), session: from, adapter: fake, epoch: "test", followers: map[uint64]chan struct{}{}}
		source.append(surface.StreamEvent{ID: "send-1", ProviderKey: "timeline:send-1", Operation: "upsert", Final: true, Kind: "toolCall", Title: send.tool, Text: send.input})
		if err := source.appendSeedItems([]surface.TimelineItem{{ID: "send-1", Kind: "toolCall", Title: "Read", Text: send.input[:sessionStreamBodyBytes], Truncated: true}}); err != nil {
			t.Fatal(err)
		}
		if item := readTool(t, d, from.ID); item.Title != "Read" || item.Agent != nil {
			t.Fatalf("title=%q agent=%+v", item.Title, item.Agent)
		}
	})
}

func TestALongSendReadFromOlderHistoryKeepsItsCard(t *testing.T) {
	send := longSends(t)[3]
	home := t.TempDir()
	session := surface.Session{ID: "long-send-history", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Status: surface.StatusIdle, Transcript: filepath.Join(home, ".claude", "projects", "work", "long-send-history.jsonl")}
	longSendTranscript(t, session.Transcript, send)
	r := hostRegistry(t)
	if err := r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	claude := claudesurface.NewClaude(nil, home)
	d := newTestDaemon(t, r, []surface.Surface{claude})
	page, err := d.readProviderHistoryPage(context.Background(), &session, claude, 0, 20)
	if err != nil {
		t.Fatal(err)
	}
	for _, item := range page.Items {
		if item.Kind == "toolCall" {
			checkLongSendCard(t, "older history", item, send)
			return
		}
	}
	t.Fatalf("older history has no tool row: %+v", page.Items)
}
