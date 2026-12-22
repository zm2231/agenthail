package daemon

import (
	"bufio"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"sync"
	"testing"
	"time"
	"unicode/utf8"

	"github.com/zm2231/agenthail/internal/apitime"
	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/claudesurface"
	"github.com/zm2231/agenthail/internal/surface/transcript"
	"github.com/zm2231/agenthail/internal/testkit"
)

type resultHistorySurface struct {
	*daemonSurface
	mu    sync.Mutex
	older []surface.TimelineItem
	err   error
}

func (s *resultHistorySurface) ReadSession(_ context.Context, _ *surface.Session, request surface.SessionReadRequest) (*surface.SessionReadResult, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if request.Before == 0 {
		return &surface.SessionReadResult{Items: []surface.TimelineItem{{ID: "ask", Kind: "message", Role: "user", Text: "ask"}}, NextBefore: 7, Source: "local-transcript"}, nil
	}
	if s.err != nil {
		return nil, s.err
	}
	return &surface.SessionReadResult{Items: append([]surface.TimelineItem(nil), s.older...), Source: "local-transcript"}, nil
}

func (s *resultHistorySurface) set(older []surface.TimelineItem, err error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.older, s.err = older, err
}

func (s *resultHistorySurface) Stream(ctx context.Context, _ *surface.Session, _ string, _ func(surface.StreamEvent), _ time.Duration) error {
	<-ctx.Done()
	return ctx.Err()
}

type resultLimitFixture struct {
	url     string
	history *resultHistorySurface
	reg     *registry.Registry
	source  *sessionSource
}

func newResultLimitFixture(t *testing.T) *resultLimitFixture {
	t.Helper()
	_, reg, fake, from, _ := daemonFixture(t)
	fake.caps.Stream = true
	history := &resultHistorySurface{daemonSurface: fake}
	d := newTestDaemon(t, reg, []surface.Surface{history})
	server := httptest.NewServer(dashboardRouter(d))
	t.Cleanup(func() {
		server.CloseClientConnections()
		server.Close()
		d.sources.shutdown()
	})
	f := &resultLimitFixture{url: server.URL, history: history, reg: reg}
	f.page(t, "")
	d.sources.mu.Lock()
	f.source = d.sources.sources[from.ID]
	d.sources.mu.Unlock()
	if f.source == nil {
		f.source = &sessionSource{ctx: context.Background(), manager: d.sources, session: from, epoch: "limit", followers: map[uint64]chan struct{}{}}
	}
	return f
}

func (f *resultLimitFixture) live(t *testing.T) *sessionSource {
	t.Helper()
	manager := f.source.manager
	manager.mu.Lock()
	defer manager.mu.Unlock()
	source := manager.sources["from"]
	if source == nil {
		t.Fatal("no source follows the session")
	}
	return source
}

func (f *resultLimitFixture) result(id, text string) {
	f.source.append(surface.StreamEvent{ID: id, ProviderKey: "timeline:" + id, Version: uint64(len(text)), Operation: "upsert", Kind: "toolResult", Title: "Tool result", CallID: "call", Text: text})
}

func fetch(t *testing.T, target string) (int, []byte) {
	t.Helper()
	request, err := http.NewRequest(http.MethodGet, target, nil)
	if err != nil {
		t.Fatal(err)
	}
	request.Header.Set("Authorization", "Bearer secret")
	response, err := http.DefaultClient.Do(request)
	if err != nil {
		t.Fatal(err)
	}
	defer response.Body.Close()
	var body json.RawMessage
	if err := json.NewDecoder(response.Body).Decode(&body); err != nil {
		t.Fatalf("status %d: %v", response.StatusCode, err)
	}
	return response.StatusCode, body
}

func pageItems(t *testing.T, target string) map[string]surface.TimelineItem {
	t.Helper()
	status, body := fetch(t, target)
	var page struct {
		Timeline surface.SessionTimeline `json:"timeline"`
	}
	if err := json.Unmarshal(body, &page); err != nil || status != http.StatusOK {
		t.Fatalf("page status=%d err=%v", status, err)
	}
	items := map[string]surface.TimelineItem{}
	for _, item := range page.Timeline.Items {
		items[item.ID] = item
	}
	return items
}

func (f *resultLimitFixture) page(t *testing.T, query string) map[string]surface.TimelineItem {
	t.Helper()
	return pageItems(t, f.url+"/api/v1/session?id=from&timeline=1&limit=40"+query)
}

func (f *resultLimitFixture) older(t *testing.T, query string) map[string]surface.TimelineItem {
	t.Helper()
	return f.page(t, fmt.Sprintf("&timelineBefore=%d%s", encodeProviderHistoryCursor(7), query))
}

type bodyAnswer struct {
	Version   uint64 `json:"version"`
	Start     int    `json:"start"`
	End       int    `json:"end"`
	Total     int    `json:"total"`
	Body      string `json:"body"`
	Truncated bool   `json:"truncated"`
	Error     struct {
		Code string `json:"code"`
	} `json:"error"`
}

func readBody(t *testing.T, base, session, ref, query string) (int, bodyAnswer) {
	t.Helper()
	status, body := fetch(t, base+"/api/v1/session-stream-body?id="+url.QueryEscape(session)+"&ref="+url.QueryEscape(ref)+"&"+query)
	var answer bodyAnswer
	if err := json.Unmarshal(body, &answer); err != nil {
		t.Fatal(err)
	}
	return status, answer
}

func (f *resultLimitFixture) body(t *testing.T, ref, query string) (int, bodyAnswer) {
	t.Helper()
	return readBody(t, f.url, "from", ref, query)
}

type streamedRow struct {
	Raw  string
	Type string                `json:"type"`
	Data json.RawMessage       `json:"data"`
	Item *surface.TimelineItem `json:"item"`
}

func (r streamedRow) payload(t *testing.T) sessionJournalPayload {
	t.Helper()
	var payload sessionJournalPayload
	if err := json.Unmarshal(r.Data, &payload); err != nil {
		t.Fatal(err)
	}
	return payload
}

func openRows(t *testing.T, target string) func() streamedRow {
	t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	t.Cleanup(cancel)
	request, err := http.NewRequestWithContext(ctx, http.MethodGet, target, nil)
	if err != nil {
		t.Fatal(err)
	}
	request.Header.Set("Authorization", "Bearer secret")
	response, err := http.DefaultClient.Do(request)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { response.Body.Close() })
	if response.StatusCode != http.StatusOK {
		t.Fatalf("stream status=%d", response.StatusCode)
	}
	reader := bufio.NewReader(response.Body)
	return func() streamedRow {
		t.Helper()
		for {
			line, err := reader.ReadString('\n')
			if err != nil {
				t.Fatal(err)
			}
			data, ok := strings.CutPrefix(line, "data: ")
			if !ok {
				continue
			}
			row := streamedRow{Raw: strings.TrimSuffix(data, "\n")}
			if err := json.Unmarshal([]byte(data), &row); err != nil {
				t.Fatal(err)
			}
			return row
		}
	}
}

func (f *resultLimitFixture) stream(t *testing.T, query string) func(id string) streamedRow {
	t.Helper()
	next := openRows(t, f.url+"/api/v1/session-stream?id=from&after=0"+query)
	return func(id string) streamedRow {
		t.Helper()
		for {
			if row := next(); row.Item != nil && row.Item.ID == id {
				return row
			}
		}
	}
}

func checkShortened(t *testing.T, label string, item surface.TimelineItem, full string, limit int) {
	t.Helper()
	if !item.Truncated || item.BodyRef == "" || len(item.Text) > limit || !utf8.ValidString(item.Text) || !strings.HasPrefix(full, item.Text) || len(item.Text) <= limit-utf8.UTFMax {
		t.Fatalf("%s: %d bytes truncated=%v ref=%q, want at most %d bytes of the full text and a ref", label, len(item.Text), item.Truncated, item.BodyRef, limit)
	}
}

func TestAResultLimitShortensOnlyToolResultsAndTheirRefsReadBackWhole(t *testing.T) {
	f := newResultLimitFixture(t)
	call := `{"command":"` + strings.Repeat("c", 3000) + `"}`
	reply := strings.Repeat("reply ", 600)
	results := map[string]string{
		"small":              "ok",
		"exact":              strings.Repeat("e", 1024),
		"plain":              strings.Repeat("grüße ", 500),
		"odd id +/%25&=#? é": strings.Repeat("odd ", 700),
		"large":              strings.Repeat("large ü ", 4000),
	}
	f.source.append(surface.StreamEvent{ID: "call-1", ProviderKey: "timeline:call-1", Version: 1, Operation: "upsert", Kind: "toolCall", Title: "Bash", CallID: "call", Text: call})
	f.source.append(surface.StreamEvent{ID: "reply-1", ProviderKey: "timeline:reply-1", Version: 1, Operation: "upsert", Kind: "message", Role: "assistant", Text: reply})
	f.source.append(surface.StreamEvent{ID: "reply-2", ProviderKey: "timeline:reply-2", Version: 1, Operation: "upsert", Kind: "message", Role: "assistant", Text: strings.Repeat(reply, 8)})
	for id, text := range results {
		f.result(id, text)
	}
	view := `{"agenthailView":{"name":"chart","title":"Chart","height":200,"version":3},"then":"` + strings.Repeat("v", 4000) + `"}`
	f.result("view", view)
	results["view"] = view

	whole, page := f.page(t, ""), f.page(t, "&resultLimit=1024")
	if page["call-1"].Text != call || page["reply-1"].Text != reply || page["reply-2"].BodyRef == "" || !reflect.DeepEqual(page["reply-2"], whole["reply-2"]) {
		t.Fatal("a result limit changed a tool call or a message")
	}
	if page["view"].View == nil || page["view"].View.Name != "chart" {
		t.Fatalf("a shortened view result lost its view: %+v", page["view"].View)
	}
	for id, text := range results {
		if len(text) <= 1024 {
			if !reflect.DeepEqual(page[id], whole[id]) || page[id].Text != text {
				t.Fatalf("%s fits the limit and changed: %+v", id, page[id])
			}
			continue
		}
		checkShortened(t, id, page[id], text, 1024)
		if whole[id].BodyRef != "" && page[id].BodyRef != whole[id].BodyRef {
			t.Fatalf("%s lost its own ref", id)
		}
		status, body := f.body(t, page[id].BodyRef, "start=0")
		if status != http.StatusOK || body.Body != text || body.Total != len(text) || body.Truncated {
			t.Fatalf("%s read back status=%d total=%d of %d", id, status, body.Total, len(text))
		}
		if status, _ := readBody(t, f.url, "to", page[id].BodyRef, "start=0"); status != http.StatusNotFound {
			t.Fatalf("%s read through another session answered %d", id, status)
		}
		row := f.stream(t, "&resultLimit=1024")(id)
		payload := row.payload(t)
		if !reflect.DeepEqual(*row.Item, page[id]) || payload.Body != page[id].Text || payload.BodyRef != page[id].BodyRef || !payload.Truncated {
			t.Fatalf("%s streams as item %d bytes, data %d bytes; the page has %d", id, len(row.Item.Text), len(payload.Body), len(page[id].Text))
		}
	}
	if got := f.stream(t, "&resultLimit=1024")("call-1"); got.Item.Text != call || got.payload(t).Body != call {
		t.Fatal("a result limit changed a streamed tool call")
	}
	if status, _ := f.body(t, "row.timeline%3Acall-1", "start=0"); status != http.StatusNotFound {
		t.Fatalf("a row ref read a tool call: %d", status)
	}
}

func TestWithoutAResultLimitAResultIsSentAsStored(t *testing.T) {
	f := newResultLimitFixture(t)
	text := strings.Repeat("<stored> é ", 400)
	f.result("stored", text)
	if item := f.page(t, "")["stored"]; item.Text != text || item.Truncated || item.BodyRef != "" {
		t.Fatalf("the page changed a stored result: %d bytes truncated=%v ref=%q", len(item.Text), item.Truncated, item.BodyRef)
	}
	entry, found, err := f.reg.SessionJournalEntryByProviderKey("from", "timeline:stored")
	if err != nil || !found {
		t.Fatal(err)
	}
	for _, query := range []string{"", "&resultLimit=", "&resultLimit=1000000"} {
		row := f.stream(t, query)("stored")
		if string(row.Data) != string(apitime.Normalize(entry.Payload)) || row.Item.Text != text {
			t.Fatalf("%q: the stream did not send the journal row as stored", query)
		}
	}
}

func TestAResultWhoseFullTextWasNotKeptIsNotShortened(t *testing.T) {
	f := newResultLimitFixture(t)
	text := strings.Repeat("kept part ", 300)
	f.source.append(surface.StreamEvent{ID: "partial", ProviderKey: "timeline:partial", Version: 1, Operation: "upsert", Kind: "toolResult", Text: text, Truncated: true, TruncationReason: transcript.ToolOutputLimit})
	paged, streamed := f.page(t, "&resultLimit=1024")["partial"], f.stream(t, "&resultLimit=1024")("partial")
	if paged.Text != text || paged.BodyRef != "" || streamed.Item.Text != text || streamed.payload(t).Body != text {
		t.Fatalf("a result with no full text was cut to %d and %d bytes", len(paged.Text), len(streamed.Item.Text))
	}
}

func TestAOneByteResultLimitKeepsValidTextAndAWorkingRef(t *testing.T) {
	f := newResultLimitFixture(t)
	f.result("accent", "é first")
	f.result("plain", "plain")
	page := f.page(t, "&resultLimit=1")
	for id, want := range map[string][2]string{"accent": {"", "é first"}, "plain": {"p", "plain"}} {
		row := f.stream(t, "&resultLimit=1")(id)
		if page[id].Text != want[0] || row.Item.Text != want[0] || !page[id].Truncated {
			t.Fatalf("%s: page %q stream %q, want %q", id, page[id].Text, row.Item.Text, want[0])
		}
		if status, body := f.body(t, page[id].BodyRef, "start=0"); status != http.StatusOK || body.Body != want[1] {
			t.Fatalf("%s read back %d %q", id, status, body.Body)
		}
	}
}

func TestAnInvalidResultLimitIsRefused(t *testing.T) {
	f := newResultLimitFixture(t)
	for _, value := range []string{"0", "-1", "many", "1.5", "99999999999999999999"} {
		for _, path := range []string{"/api/v1/session?timeline=1&", "/api/v1/session-stream?after=0&"} {
			status, body := fetch(t, f.url+path+"id=from&resultLimit="+value)
			var answer bodyAnswer
			if err := json.Unmarshal(body, &answer); err != nil || status != http.StatusBadRequest || answer.Error.Code != "invalid_result_limit" {
				t.Fatalf("%s with %s answered %d %s", path, value, status, body)
			}
		}
	}
}

func TestAResultGrowingPastTheLimitStaysTheSameShortenedItem(t *testing.T) {
	for _, role := range []string{"", "assistant"} {
		t.Run("role="+role, func(t *testing.T) {
			f := newResultLimitFixture(t)
			next := f.stream(t, "&resultLimit=1024")
			grow := func(text string) surface.TimelineItem {
				t.Helper()
				f.live(t).append(surface.StreamEvent{ID: "grows", ProviderKey: "timeline:grows", Version: uint64(len(text)), Operation: "upsert", Kind: "toolResult", Role: role, Text: text})
				row := next("grows")
				if row.Type != "item" || row.payload(t).Body != row.Item.Text {
					t.Fatalf("a growing result was sent as %q", row.Type)
				}
				if page := f.page(t, "&resultLimit=1024")["grows"]; !reflect.DeepEqual(page, *row.Item) {
					t.Fatalf("the page and the stream differ at %d bytes", len(text))
				}
				return *row.Item
			}
			if item := grow(strings.Repeat("g", 1000)); item.Truncated || len(item.Text) != 1000 {
				t.Fatalf("under the limit: %d bytes truncated=%v", len(item.Text), item.Truncated)
			}
			middle := strings.Repeat("g", 9000)
			small := grow(middle)
			checkShortened(t, "past the limit", small, middle, 1024)
			_, first := f.body(t, small.BodyRef, "start=0&end=4000")
			long := strings.Repeat("g", 40000)
			large := grow(long)
			checkShortened(t, "past the inline body", large, long, 1024)
			if large.Text != small.Text || large.BodyRef == small.BodyRef {
				t.Fatalf("the long result shows %d bytes under ref %q", len(large.Text), large.BodyRef)
			}
			for _, ref := range []string{small.BodyRef, large.BodyRef} {
				if status, body := f.body(t, ref, "start=0"); status != http.StatusOK || body.Body != long {
					t.Fatalf("ref %q read %d bytes, status %d", ref, len(body.Body), status)
				}
			}
			if status, body := f.body(t, small.BodyRef, fmt.Sprintf("start=4000&version=%d", first.Version)); status != http.StatusConflict || body.Error.Code != bodyRewrittenCode {
				t.Fatalf("a range of the body before it grew answered %d", status)
			}
		})
	}
}

func TestARangedReadOfAShortenedResultNoticesARewriteAndIgnoresOtherChanges(t *testing.T) {
	f := newResultLimitFixture(t)
	text := strings.Repeat("0123456789", 500)
	f.result("ranged", text)
	ref := f.page(t, "&resultLimit=1024")["ranged"].BodyRef
	status, head := f.body(t, ref, "start=0&end=2000")
	if status != http.StatusOK || head.Body != text[:2000] || !head.Truncated || head.Version == 0 {
		t.Fatalf("first range: %d %+v", status, head)
	}
	f.source.append(surface.StreamEvent{ID: "ranged", ProviderKey: "timeline:ranged", Version: uint64(len(text)), Operation: "upsert", Kind: "toolResult", Title: "Tool result", CallID: "call", Status: "error", Text: text})
	rest := fmt.Sprintf("start=2000&version=%d", head.Version)
	if status, tail := f.body(t, ref, rest); status != http.StatusOK || head.Body+tail.Body != text || tail.Version != head.Version {
		t.Fatalf("a range after only the status changed: %d, %d bytes", status, len(tail.Body))
	}
	f.result("ranged", strings.Replace(text, "0", "x", 1))
	status, refused := f.body(t, ref, rest)
	if status != http.StatusConflict || refused.Error.Code != bodyRewrittenCode || refused.Version == head.Version || refused.Total != len(text) {
		t.Fatalf("a range of the rewritten result: %d %+v", status, refused)
	}
	if status, bad := f.body(t, ref, "start=9999999"); status != http.StatusBadRequest || bad.Error.Code != "invalid_range" {
		t.Fatalf("a range past the end: %d %+v", status, bad)
	}
}

func TestAShortenedResultNoLongerKeptIsUnavailable(t *testing.T) {
	f := newResultLimitFixture(t)
	text := strings.Repeat("kept ", 500)
	f.result("removed", text)
	f.result("trimmed", text)
	page := f.page(t, "&resultLimit=1024")
	f.source.append(surface.StreamEvent{ID: "removed", ProviderKey: "timeline:removed", Operation: "remove", Kind: "toolResult", Final: true})
	if status, body := f.body(t, page["removed"].BodyRef, "start=0"); status != http.StatusNotFound || body.Error.Code != "body_unavailable" {
		t.Fatalf("a removed result answered %d %q", status, body.Error.Code)
	}
	payload := []byte(`{"itemId":"newest","op":"upsert","kind":"notice","ts":"2026-12-22T00:00:00Z"}`)
	if _, _, err := f.reg.AppendSessionJournalEntry(registry.SessionJournalEntry{SessionID: "from", Kind: "notice", ProviderKey: "newest", Payload: payload}, registry.SessionJournalRetention{Count: 1, Bytes: 1 << 20}); err != nil {
		t.Fatal(err)
	}
	for _, ref := range []string{page["trimmed"].BodyRef, "row.", "row.%zz", "past.", "past.7", "past.x.y", "past.0.y"} {
		if status, body := f.body(t, ref, "start=0"); status != http.StatusNotFound || body.Error.Code != "body_unavailable" {
			t.Fatalf("ref %q answered %d %q", ref, status, body.Error.Code)
		}
	}
}

func TestAShortenedResultFromProviderHistoryReadsBackFromThatHistory(t *testing.T) {
	f := newResultLimitFixture(t)
	text := strings.Repeat("ölder ", 600)
	history := []surface.TimelineItem{
		{ID: "older-ask", Kind: "message", Role: "user", Text: "older ask"},
		{ID: "older +/%.1", Kind: "toolResult", Title: "Tool result", Text: text},
		{ID: "older-cut", Kind: "toolResult", Title: "Tool result", Text: text, Truncated: true},
	}
	f.history.set(history, nil)
	if item := f.older(t, "")["older +/%.1"]; item.Text != text || item.BodyRef != "" {
		t.Fatalf("history without a limit changed: %d bytes ref=%q", len(item.Text), item.BodyRef)
	}
	page := f.older(t, "&resultLimit=1024")
	item := page["older +/%.1"]
	checkShortened(t, "history", item, text, 1024)
	if page["older-cut"].Text != text {
		t.Fatal("a history result with no full text was cut")
	}
	status, head := f.body(t, item.BodyRef, "start=0&end=1000")
	if status != http.StatusOK || !strings.HasPrefix(text, head.Body) || head.Total != len(text) {
		t.Fatalf("history body: %d %+v", status, head)
	}
	rest := fmt.Sprintf("start=%d&version=%d", head.End, head.Version)
	if status, tail := f.body(t, item.BodyRef, rest); status != http.StatusOK || head.Body+tail.Body != text {
		t.Fatalf("the rest of the history body: %d", status)
	}
	f.history.set(nil, errors.New("disk busy"))
	if status, body := f.body(t, item.BodyRef, "start=0"); status != http.StatusServiceUnavailable || body.Error.Code != "body_unreadable" {
		t.Fatalf("an unreadable history answered %d %q", status, body.Error.Code)
	}
	f.history.set(nil, surface.ErrTranscriptCursor)
	if status, body := f.body(t, item.BodyRef, "start=0"); status != http.StatusNotFound || body.Error.Code != "body_unavailable" {
		t.Fatalf("a history the cursor is past answered %d %q", status, body.Error.Code)
	}
}

func replaceFile(t *testing.T, path, data string) {
	t.Helper()
	if err := os.WriteFile(path, []byte(data), 0600); err != nil {
		t.Fatal(err)
	}
}

func TestAHistoryRefNeverReadsAnotherResultAfterTheTranscriptIsRewritten(t *testing.T) {
	home := t.TempDir()
	path := filepath.Join(home, ".claude", "projects", "work", "rewritten.jsonl")
	if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
		t.Fatal(err)
	}
	result := func(text string) string {
		return strings.Replace(claudeTurns("from", 1, 3), `"content":"ok"`, `"content":"`+strings.Repeat(text, 600)+`"`, -1)
	}
	replaceFile(t, path, result("first "))
	_, reg, _, _, _ := daemonFixture(t)
	session := surface.Session{ID: "rewritten", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Transcript: path}
	if err := reg.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	d := newTestDaemon(t, reg, []surface.Surface{claudesurface.NewClaude(nil, home)})
	defer d.sources.shutdown()
	server := httptest.NewServer(dashboardRouter(d))
	defer server.Close()
	end := encodeProviderHistoryCursor(int64(len(result("first "))))
	page := pageItems(t, fmt.Sprintf("%s/api/v1/session?id=rewritten&timeline=1&limit=5&resultLimit=100&timelineBefore=%d", server.URL, end))
	refs := 0
	for _, item := range page {
		if item.Kind != "toolResult" {
			continue
		}
		refs++
		if status, body := readBody(t, server.URL, "rewritten", item.BodyRef, "start=0"); status != http.StatusOK || body.Body != strings.Repeat("first ", 600) {
			t.Fatalf("before the rewrite: %d", status)
		}
	}
	if refs != 3 {
		t.Fatalf("the history page held %d results", refs)
	}
	for _, rewritten := range []string{result("other "), claudeTurns("from", 7, 7)} {
		replaceFile(t, path, rewritten)
		for _, item := range page {
			if item.Kind != "toolResult" {
				continue
			}
			if status, body := readBody(t, server.URL, "rewritten", item.BodyRef, "start=0"); status != http.StatusNotFound || body.Error.Code != "body_unavailable" {
				t.Fatalf("after the rewrite: %d %q", status, body.Error.Code)
			}
		}
	}
}

func TestABodyReadReturnsUpToItsCapAndRefusesALargerRange(t *testing.T) {
	f := newResultLimitFixture(t)
	text := strings.Repeat("b", sessionBodyRangeBytes+500)
	f.result("huge", text)
	ref := f.page(t, "")["huge"].BodyRef
	status, first := f.body(t, ref, "start=0")
	if status != http.StatusOK || first.End != sessionBodyRangeBytes || !first.Truncated {
		t.Fatalf("a read with no end: %d end=%d", status, first.End)
	}
	if status, last := f.body(t, ref, fmt.Sprintf("start=%d&version=%d", first.End, first.Version)); status != http.StatusOK || first.Body+last.Body != text || last.Truncated {
		t.Fatalf("the rest: %d end=%d", status, last.End)
	}
	if status, refused := f.body(t, ref, fmt.Sprintf("start=0&end=%d", sessionBodyRangeBytes+1)); status != http.StatusBadRequest || refused.Error.Code != "invalid_range" {
		t.Fatalf("a range over the cap answered %d", status)
	}
}

func TestAResultLimitReachesAPairedHostAndAnOlderOneAnswersWhole(t *testing.T) {
	local, remote, record := pairedFederation(t)
	server := httptest.NewServer(local.handler)
	t.Cleanup(func() {
		server.CloseClientConnections()
		server.Close()
	})
	source := &sessionSource{ctx: context.Background(), manager: remote.daemon.sources, session: surface.Session{ID: "remote-a", Surface: surface.KindCodex}, epoch: "paired", followers: map[uint64]chan struct{}{}}
	small, large := strings.Repeat("small é ", 500), strings.Repeat("large é ", 10000)
	for id, text := range map[string]string{"small +1": small, "large": large} {
		source.append(surface.StreamEvent{ID: id, ProviderKey: "timeline:" + id, Version: 1, Operation: "upsert", Kind: "toolResult", Text: text})
	}
	session := hosts.Qualify(record.ID, "remote-a")
	read := func(limit string) (map[string]surface.TimelineItem, map[string]streamedRow) {
		t.Helper()
		query := "id=" + url.QueryEscape(session) + limit
		next := openRows(t, server.URL+"/api/v1/session-stream?after=0&"+query)
		rows := map[string]streamedRow{}
		for len(rows) < 2 {
			if row := next(); row.Item != nil && row.Item.Kind == "toolResult" {
				rows[row.Item.ID] = row
			}
		}
		return pageItems(t, server.URL+"/api/v1/session?timeline=1&"+query), rows
	}
	page, rows := read("&resultLimit=1024")
	for id, text := range map[string]string{"small +1": small, "large": large} {
		checkShortened(t, id, page[id], text, 1024)
		if !reflect.DeepEqual(*rows[id].Item, page[id]) || rows[id].payload(t).Body != page[id].Text {
			t.Fatalf("%s: the paired host's stream and page differ", id)
		}
		if status, body := readBody(t, server.URL, session, page[id].BodyRef, "start=0"); status != http.StatusOK || body.Body != text {
			t.Fatalf("%s read back through the paired host: %d, %d bytes", id, status, len(body.Body))
		}
	}

	remote.gate.unlimitedResults.Store(true)
	page, rows = read("&resultLimit=1024")
	if page["small +1"].Text != small || page["small +1"].BodyRef != "" || rows["small +1"].Item.Text != small {
		t.Fatal("an older paired host's result did not arrive whole")
	}
	ref, got := page["large"].BodyRef, ""
	for reads := 0; ; reads++ {
		status, part := readBody(t, server.URL, session, ref, fmt.Sprintf("start=%d", len(got)))
		if status != http.StatusOK || reads > 10 {
			t.Fatalf("read %d of an older host's body: %d", reads, status)
		}
		got += part.Body
		if !part.Truncated {
			break
		}
	}
	if got != large {
		t.Fatalf("an older host's body read back as %d of %d bytes", len(got), len(large))
	}
	if status, refused := readBody(t, server.URL, session, ref, "start=0&end=20000"); status != http.StatusBadRequest || refused.Error.Code != "invalid_range" {
		t.Fatalf("a range over an older host's cap answered %d", status)
	}
}

func TestAShortenedResultReadsBackAfterItsSessionMovesToAnotherHost(t *testing.T) {
	briefPageHolds(t)
	a, b, _ := moveMesh(t, nil)
	if _, err := a.reg.AddProject(registry.ProjectRecord{ID: "project-widget", WorkspaceRoot: a.host.Cwd, Title: "widget", Added: true}, ""); err != nil {
		t.Fatal(err)
	}
	session := startMovable(t, a)
	passes(a)
	text := strings.Repeat("moved ", 600)
	stored, err := a.reg.Session(session.ID)
	if err != nil {
		t.Fatal(err)
	}
	appendToFile(t, stored.Transcript, strings.Replace(claudeTurns(session.ID, 50, 50), `"content":"ok"`, `"content":"`+text+`"`, 1))
	shortened := func(node *moveNode) (found surface.TimelineItem) {
		response := node.request(t, http.MethodGet, "/api/v1/session?timeline=1&limit=40&resultLimit=1024&wait=1&id="+url.QueryEscape(session.ID), nil)
		var page struct {
			Timeline surface.SessionTimeline `json:"timeline"`
		}
		if response.Code != http.StatusOK || json.Unmarshal(response.Body.Bytes(), &page) != nil {
			return found
		}
		for _, item := range page.Timeline.Items {
			if item.Kind == "toolResult" && strings.HasPrefix(text, item.Text) && item.Truncated {
				found = item
			}
		}
		return found
	}
	var held surface.TimelineItem
	testkit.Eventually(t, "the long result on the first host", 10*time.Second, func() bool {
		held = shortened(a)
		return held.BodyRef != ""
	})
	if _, err := a.daemon.moveSession(context.Background(), sessionMoveRequest{SessionID: session.ID, Host: "b"}); err != nil {
		t.Fatal(err)
	}
	passes(b)
	idleOn(t, b, session.ID)
	testkit.Eventually(t, "the long result on the new host", 10*time.Second, func() bool { return shortened(b).BodyRef != "" })
	response := b.request(t, http.MethodGet, "/api/v1/session-stream-body?start=0&id="+url.QueryEscape(session.ID)+"&ref="+url.QueryEscape(held.BodyRef), nil)
	var body bodyAnswer
	if err := json.Unmarshal(response.Body.Bytes(), &body); err != nil || response.Code != http.StatusOK || body.Body != text {
		t.Fatalf("the ref held from before the move answered %d with %d bytes", response.Code, len(body.Body))
	}
}
