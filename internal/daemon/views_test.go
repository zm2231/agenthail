package daemon

import (
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"syscall"
	"testing"

	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/views"
)

func viewRequest(t *testing.T, f askFixture, method, path string, body string) *httptest.ResponseRecorder {
	t.Helper()
	request := httptest.NewRequest(method, path, strings.NewReader(body))
	request.Header.Set("Authorization", "Bearer "+dashboardTestToken)
	if body != "" {
		request.Header.Set("Content-Type", "application/json")
	}
	recorder := httptest.NewRecorder()
	f.handler.ServeHTTP(recorder, request)
	return recorder
}

func TestAViewAnAgentShowsIsStoredServedSandboxedAndMarkedOnItsResult(t *testing.T) {
	f := newAskFixture(t)
	out, refused := callMCP(t, f.person, "agenthail_view", map[string]any{"name": "sales", "title": "Sales by month", "html": "<p>chart</p>", "height": 240})
	if refused {
		t.Fatalf("refused: %v", out)
	}
	marker, _ := out[surface.ViewResultKey].(map[string]any)
	if marker["name"] != "sales" || marker["title"] != "Sales by month" || marker["version"] != float64(1) || marker["height"] != float64(240) {
		t.Fatalf("result=%v", out)
	}
	encoded, _ := json.Marshal(out)
	item := surface.PresentTimelineItem(surface.TimelineItem{Kind: "toolResult", Text: string(encoded)})
	if item.View == nil || item.View.Name != "sales" || item.View.Version != 1 {
		t.Fatalf("the result's item carries no view: %+v", item.View)
	}
	if other := surface.PresentTimelineItem(surface.TimelineItem{Kind: "message", Role: "assistant", Text: string(encoded)}); other.View != nil {
		t.Fatalf("an assistant message quoting the marker shows a view")
	}

	served := viewRequest(t, f, http.MethodGet, "/api/v1/session-view?sessionId="+url.QueryEscape(f.from.ID)+"&name=sales", "")
	if served.Code != http.StatusOK || served.Body.String() != "<p>chart</p>" {
		t.Fatalf("served %d %q", served.Code, served.Body.String())
	}
	if csp := served.Header().Get("Content-Security-Policy"); !strings.Contains(csp, "sandbox") {
		t.Fatalf("served without a sandbox: %q", csp)
	}
	if served.Header().Get("X-Agenthail-View-Version") != "1" {
		t.Fatalf("version header %q", served.Header().Get("X-Agenthail-View-Version"))
	}

	callMCP(t, f.person, "agenthail_view", map[string]any{"name": "sales", "title": "Sales", "html": "<p>v2</p>"})
	listed := viewRequest(t, f, http.MethodGet, "/api/v1/session-view?sessionId="+url.QueryEscape(f.from.ID), "")
	var list struct {
		Views []struct {
			Name    string `json:"name"`
			Version int    `json:"version"`
		} `json:"views"`
	}
	if err := json.Unmarshal(listed.Body.Bytes(), &list); err != nil || len(list.Views) != 1 || list.Views[0].Version != 2 {
		t.Fatalf("list %s err=%v", listed.Body.String(), err)
	}

	if missing := viewRequest(t, f, http.MethodGet, "/api/v1/session-view?sessionId="+url.QueryEscape(f.to.ID)+"&name=sales", ""); missing.Code != http.StatusNotFound {
		t.Fatalf("another session's view served: %d", missing.Code)
	}
}

func TestAViewReadsAsItsSessionAndCannotWrite(t *testing.T) {
	f := newAskFixture(t)
	callMCP(t, f.person, "agenthail_view", map[string]any{"name": "board", "title": "Board", "html": "<p>x</p>"})
	path := "/api/v1/session-view/call?sessionId=" + url.QueryEscape(f.from.ID) + "&name=board"

	read := viewRequest(t, f, http.MethodPost, path, `{"op":"read","tool":"agenthail_whoami"}`)
	if read.Code != http.StatusOK {
		t.Fatalf("whoami %d %s", read.Code, read.Body.String())
	}
	var who struct {
		SessionID string `json:"sessionId"`
	}
	body, _ := io.ReadAll(read.Body)
	if err := json.Unmarshal(body, &who); err != nil || who.SessionID != f.from.ID {
		t.Fatalf("whoami answered as %q, not the view's session: %s", who.SessionID, body)
	}

	if write := viewRequest(t, f, http.MethodPost, path, `{"op":"read","tool":"agenthail_send","args":{"target":"x","message":"y"}}`); write.Code != http.StatusForbidden {
		t.Fatalf("a write tool ran from a view: %d %s", write.Code, write.Body.String())
	}
	if bad := viewRequest(t, f, http.MethodPost, path, `{"op":"read","tool":"agenthail_read","args":{"nope":1}}`); bad.Code != http.StatusUnprocessableEntity {
		t.Fatalf("unknown argument: %d %s", bad.Code, bad.Body.String())
	}
	if unknown := viewRequest(t, f, http.MethodPost, "/api/v1/session-view/call?sessionId="+url.QueryEscape(f.from.ID)+"&name=gone", `{"op":"read","tool":"agenthail_whoami"}`); unknown.Code != http.StatusNotFound {
		t.Fatalf("a call for a view that doesn't exist: %d", unknown.Code)
	}
}

func TestAViewFromAFileMustBeInTheSessionsFolders(t *testing.T) {
	f := newAskFixture(t)
	outside := filepath.Join(t.TempDir(), "page.html")
	if err := os.WriteFile(outside, []byte("<p>secret</p>"), 0o600); err != nil {
		t.Fatal(err)
	}
	if out, refused := callMCP(t, f.person, "agenthail_view", map[string]any{"name": "page", "title": "Page", "path": outside}); !refused {
		t.Fatalf("a file outside the session's folders was shown: %v", out)
	}
	for label, args := range map[string]map[string]any{
		"both":     {"name": "a", "title": "A", "html": "<p>x</p>", "path": outside},
		"not html": {"name": "a", "title": "A", "path": strings.TrimSuffix(outside, ".html") + ".txt"},
		"bad name": {"name": "A B", "title": "A", "html": "<p>x</p>"},
		"vh":       {"name": "a", "title": "A", "html": "<div style='height:100vh'></div>"},
	} {
		if out, refused := callMCP(t, f.person, "agenthail_view", args); !refused {
			t.Errorf("%s: shown: %v", label, out)
		}
	}
}

func TestAViewFileIsReadInItsFolderAndALinkOutIsRefused(t *testing.T) {
	work := t.TempDir()
	outside := filepath.Join(t.TempDir(), "secret.html")
	if err := os.WriteFile(outside, []byte("<p>secret</p>"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(work, "page.html"), []byte("<p>page</p>"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(outside, filepath.Join(work, "link.html")); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(filepath.Join(work, "dir.html"), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(filepath.Join(work, "page.html"), filepath.Join(work, "inside.html")); err != nil {
		t.Fatal(err)
	}
	if err := syscall.Mkfifo(filepath.Join(work, "pipe.html"), 0o600); err != nil {
		t.Fatal(err)
	}
	caller := &mcpCaller{session: surface.Session{ID: "s", Cwd: work}}
	real, err := filepath.EvalSymlinks(work)
	if err != nil {
		t.Fatal(err)
	}
	html, refusal := viewHTML(caller, mcpViewInput{Path: filepath.Join(real, "page.html")})
	if refusal != nil || string(html) != "<p>page</p>" {
		t.Fatalf("a file in the folder: %q %+v", html, refusal)
	}
	for _, name := range []string{"link.html", "inside.html", "pipe.html", "dir.html", "missing.html"} {
		if html, refusal := viewHTML(caller, mcpViewInput{Path: filepath.Join(real, name)}); refusal == nil {
			t.Errorf("%s was read: %q", name, html)
		}
	}
}

func TestAViewFileIsCheckedWhereItWasOpenedNotWhereItWasNamed(t *testing.T) {
	base := t.TempDir()
	work := filepath.Join(base, "work")
	outside := filepath.Join(base, "outside")
	for _, dir := range []string{work, outside} {
		if err := os.Mkdir(dir, 0o700); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(filepath.Join(dir, "page.html"), []byte("<p>"+filepath.Base(dir)+"</p>"), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	folders, err := callerFolders(&mcpCaller{session: surface.Session{ID: "s", Cwd: work}})
	if err != nil || len(folders) != 1 {
		t.Fatalf("folders=%v err=%v", folders, err)
	}
	named := filepath.Join(folders[0].real, "page.html")
	if file, refusal := openInFolders(folders, named); refusal != nil {
		t.Fatalf("the folder's own page: %+v", refusal)
	} else {
		file.Close()
	}
	if err := os.Rename(work, work+"-moved"); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(outside, work); err != nil {
		t.Fatal(err)
	}
	if file, refusal := openInFolders(folders, named); refusal == nil {
		file.Close()
		t.Fatal("after the folder was swapped for a link out, the outside page was read")
	}
	if err := os.Remove(work); err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(work+"-moved", work); err != nil {
		t.Fatal(err)
	}
	if err := os.Link(filepath.Join(outside, "page.html"), filepath.Join(work, "linked.html")); err != nil {
		t.Fatal(err)
	}
	if file, refusal := openInFolders(folders, filepath.Join(folders[0].real, "linked.html")); refusal == nil {
		file.Close()
		t.Fatal("a hard link to an outside file was read")
	}
}

func TestAViewReadsNoExtensionSourceThatIsNotShared(t *testing.T) {
	f := newAskFixture(t)
	callMCP(t, f.person, "agenthail_view", map[string]any{"name": "board", "title": "Board", "html": "<p>x</p>"})
	path := "/api/v1/session-view/call?sessionId=" + url.QueryEscape(f.from.ID) + "&name=board"
	if refused := viewRequest(t, f, http.MethodPost, path, `{"op":"source","extension":"notes","source":"all"}`); refused.Code != http.StatusForbidden || !strings.Contains(refused.Body.String(), "not_shared_with_views") {
		t.Fatalf("a view read an unshared source: %d %s", refused.Code, refused.Body.String())
	}
	if refused := viewRequest(t, f, http.MethodPost, path, `{"op":"source","extension":"notes"}`); refused.Code != http.StatusBadRequest {
		t.Fatalf("a source read without a name: %d %s", refused.Code, refused.Body.String())
	}
}

func TestACodexVisualizeLineShowsItsFileAsAViewAndLeavesTheRestOfTheMessage(t *testing.T) {
	codex := t.TempDir()
	t.Setenv("CODEX_HOME", codex)
	dir := filepath.Join(codex, "visualizations", "2026", "12", "17", "thread")
	if err := os.MkdirAll(dir, 0o700); err != nil {
		t.Fatal(err)
	}
	page := filepath.Join(dir, "Latency_by-Route.html")
	if err := os.WriteFile(page, []byte(`<div id="r">p95</div>`), 0o600); err != nil {
		t.Fatal(err)
	}
	outside := filepath.Join(t.TempDir(), "secret.html")
	if err := os.WriteFile(outside, []byte("<p>secret</p>"), 0o600); err != nil {
		t.Fatal(err)
	}
	f := newAskFixture(t)
	message := func() surface.TimelineItem {
		return f.d.withVisualizations(f.from.ID, surface.TimelineItem{Kind: "message", Role: "assistant", Text: "p95 doubled on /search.\n\nvisualize{\"path\":\"" + page + "\",\"title\":\"Latency\"}\nvisualize{\"path\":\"" + outside + "\"}"})
	}
	item := message()
	name := views.NameFor(page)
	if len(item.Views) != 1 || !strings.HasPrefix(name, "latency-by-route-") || item.Views[0].Name != name || item.Views[0].Title != "Latency" || item.Views[0].Version != 1 {
		t.Fatalf("views=%+v", item.Views)
	}
	if !strings.HasPrefix(item.Shown, "p95 doubled on /search.\n\nCouldn't show secret.html: ") || strings.Contains(item.Shown, "visualize{") {
		t.Fatalf("shown=%q", item.Shown)
	}
	if !strings.Contains(item.Text, "visualize{") || !strings.Contains(mcpItem(item).Text, "visualize{") {
		t.Fatalf("an agent reading the transcript loses the visualize lines: %q", item.Text)
	}
	if again := message(); again.Views[0].Version != 1 {
		t.Fatalf("reading the message again made version %d", again.Views[0].Version)
	}
	other := filepath.Join(codex, "visualizations", "elsewhere", "Latency_by-Route.html")
	if err := os.MkdirAll(filepath.Dir(other), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(other, []byte(`<p>another</p>`), 0o600); err != nil {
		t.Fatal(err)
	}
	if elsewhere := f.d.withVisualizations(f.from.ID, surface.TimelineItem{Kind: "message", Role: "assistant", Text: "visualize{\"path\":\"" + other + "\"}"}); len(elsewhere.Views) != 1 || elsewhere.Views[0].Name == name {
		t.Fatalf("a file of the same name elsewhere shares its view: %+v", elsewhere.Views)
	}
	if err := os.WriteFile(page, []byte(`<div id="r">p95 by hour</div>`), 0o600); err != nil {
		t.Fatal(err)
	}
	if changed := message(); changed.Views[0].Version != 2 {
		t.Fatalf("a rewritten file kept version %d", changed.Views[0].Version)
	}
	served := viewRequest(t, f, http.MethodGet, "/api/v1/session-view?sessionId="+url.QueryEscape(f.from.ID)+"&name="+name, "")
	if served.Code != http.StatusOK || served.Body.String() != `<div id="r">p95 by hour</div>` {
		t.Fatalf("served %d %q", served.Code, served.Body.String())
	}
	if err := os.WriteFile(page, []byte(`<div style="height:50vh"></div>`), 0o600); err != nil {
		t.Fatal(err)
	}
	if refused := message(); len(refused.Views) != 0 || !strings.Contains(refused.Shown, "Couldn't show Latency_by-Route.html") {
		t.Fatalf("an update the page checks refuse shows the old copy: %+v %q", refused.Views, refused.Shown)
	}
	if err := os.Remove(page); err != nil {
		t.Fatal(err)
	}
	if gone := message(); len(gone.Views) != 1 || gone.Views[0].Name != name || gone.Views[0].Version != 2 {
		t.Fatalf("a view whose file was removed since it was shown: %+v %q", gone.Views, gone.Shown)
	}
	if user := f.d.withVisualizations(f.from.ID, surface.TimelineItem{Kind: "message", Role: "user", Text: "visualize{\"path\":\"" + page + "\"}"}); len(user.Views) != 0 {
		t.Fatalf("a person's message showed a view")
	}
}

func TestAViewKeepsTheStateItsPageSaves(t *testing.T) {
	f := newAskFixture(t)
	if _, refused := callMCP(t, f.person, "agenthail_view", map[string]any{"name": "board", "title": "Board", "html": "<p>x</p>"}); refused {
		t.Fatal("refused")
	}
	call := func(name, body string) *httptest.ResponseRecorder {
		return viewRequest(t, f, http.MethodPost, "/api/v1/session-view/call?sessionId="+url.QueryEscape(f.from.ID)+"&name="+name, body)
	}
	type saved struct {
		State json.RawMessage `json:"state"`
		Rev   int64           `json:"rev"`
	}
	read := func() saved {
		t.Helper()
		got := call("board", `{"op":"state"}`)
		var out saved
		if got.Code != http.StatusOK || json.Unmarshal(got.Body.Bytes(), &out) != nil {
			t.Fatalf("state %d %q", got.Code, got.Body.String())
		}
		return out
	}
	if fresh := read(); string(fresh.State) != "null" || fresh.Rev == 0 {
		t.Fatalf("fresh state %+v", fresh)
	}
	stored := call("board", `{"op":"setState","state":{"modelContent":{"range":"7d"},"privateContent":{"tab":2}}}`)
	var answer saved
	if stored.Code != http.StatusOK || json.Unmarshal(stored.Body.Bytes(), &answer) != nil || answer.Rev == 0 {
		t.Fatalf("save %d %q", stored.Code, stored.Body.String())
	}
	if got := read(); string(got.State) != `{"modelContent":{"range":"7d"},"privateContent":{"tab":2}}` || got.Rev != answer.Rev {
		t.Fatalf("saved state %+v", got)
	}
	if got := call("board", `{"op":"setState","state":"`+strings.Repeat("a", 17<<10)+`"}`); got.Code != http.StatusBadRequest {
		t.Fatalf("an oversized state answered %d", got.Code)
	}
	if got := call("nope", `{"op":"setState","state":{}}`); got.Code != http.StatusNotFound {
		t.Fatalf("a state for a view the session doesn't have answered %d", got.Code)
	}
	if got := call("board", `{"op":"setState","state":null}`); got.Code != http.StatusOK {
		t.Fatalf("clear %d", got.Code)
	}
	if got := read(); string(got.State) != "null" || got.Rev <= answer.Rev {
		t.Fatalf("cleared state %+v", got)
	}
}

func TestADecisionPinsAViewVersionAndReadsItBackAndALiveViewSaysSo(t *testing.T) {
	f := newAskFixture(t)
	show := func(html string) {
		if _, refused := callMCP(t, f.person, "agenthail_view", map[string]any{"name": "scope", "title": "Scope", "html": html}); refused {
			t.Fatal("refused")
		}
	}
	session := url.QueryEscape(f.from.ID)
	page := func(query string) *httptest.ResponseRecorder {
		return viewRequest(t, f, http.MethodGet, "/api/v1/session-view?sessionId="+session+"&name=scope"+query, "")
	}
	show("<p>v1</p>")
	if got := page(""); got.Header().Get("X-Agenthail-View-Live") != "false" {
		t.Fatalf("a page that read nothing is live: %q", got.Header().Get("X-Agenthail-View-Live"))
	}
	viewRequest(t, f, http.MethodPost, "/api/v1/session-view/call?sessionId="+session+"&name=scope", `{"op":"read","tool":"agenthail_whoami"}`)
	if got := page(""); got.Header().Get("X-Agenthail-View-Live") != "true" {
		t.Fatalf("a page that read data is not live")
	}
	pin := viewRequest(t, f, http.MethodPost, "/api/v1/session-view/pin?sessionId="+session, `{"name":"scope","holder":"ask-1"}`)
	if pin.Code != http.StatusOK || !strings.Contains(pin.Body.String(), `"version":1`) {
		t.Fatalf("pin %d %q", pin.Code, pin.Body.String())
	}
	show("<p>v2</p>")
	if got := page("&version=1"); got.Code != http.StatusOK || got.Body.String() != "<p>v1</p>" || got.Header().Get("X-Agenthail-View-Version") != "1" || got.Header().Get("X-Agenthail-View-Live") != "true" {
		t.Fatalf("pinned v1 %d %q %v", got.Code, got.Body.String(), got.Header())
	}
	if got := page(""); got.Body.String() != "<p>v2</p>" || got.Header().Get("X-Agenthail-View-Live") != "false" {
		t.Fatalf("current %q live=%q", got.Body.String(), got.Header().Get("X-Agenthail-View-Live"))
	}
	for i := range views.MaxPerSession + 1 {
		if _, err := f.d.views.Put(f.from.ID, fmt.Sprintf("other%d", i), "", 0, []byte("<p>x</p>")); err != nil {
			t.Fatal(err)
		}
	}
	if got := viewRequest(t, f, http.MethodPost, "/api/v1/session-view/call?sessionId="+session+"&name=scope&version=1", `{"op":"read","tool":"agenthail_whoami"}`); got.Code != http.StatusOK {
		t.Fatalf("the pinned page's data call after its view was pruned: %d %q", got.Code, got.Body.String())
	}
	if got := page("&version=x"); got.Code != http.StatusBadRequest {
		t.Fatalf("a bad version answered %d", got.Code)
	}
	if got := page("&version=1"); got.Code != http.StatusOK || got.Body.String() != "<p>v1</p>" {
		t.Fatalf("pinned v1 after pruning %d %q", got.Code, got.Body.String())
	}
	if got := viewRequest(t, f, http.MethodPost, "/api/v1/session-view/pin?sessionId="+session, `{"name":"scope","version":1,"holder":"ask-1","unpin":true}`); got.Code != http.StatusOK {
		t.Fatalf("unpin %d %q", got.Code, got.Body.String())
	}
	if got := page("&version=1"); got.Code != http.StatusNotFound || !strings.Contains(got.Body.String(), "view_version_gone") {
		t.Fatalf("an unpinned old version %d %q", got.Code, got.Body.String())
	}
	if got := viewRequest(t, f, http.MethodPost, "/api/v1/session-view/pin?sessionId="+session, `{"name":"scope"}`); got.Code != http.StatusBadRequest {
		t.Fatalf("a pin with no holder answered %d", got.Code)
	}
}
