package daemon

import (
	"encoding/json"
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
