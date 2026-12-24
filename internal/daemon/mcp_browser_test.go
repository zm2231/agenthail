package daemon

import (
	"bytes"
	"context"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/modelcontextprotocol/go-sdk/mcp"
	"github.com/zm2231/agenthail/internal/browserhost"
	"github.com/zm2231/agenthail/internal/poll"
	"github.com/zm2231/agenthail/internal/testnode"
)

type browserFixture struct {
	d      *Daemon
	host   *browserhost.Manager
	server *httptest.Server
	page   string
	parent *mcp.ClientSession
	child  *mcp.ClientSession
	token  string
}

func runTestBrowserHost(t *testing.T, d *Daemon) *browserhost.Manager {
	t.Helper()
	home, err := os.MkdirTemp("", "bh")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { os.RemoveAll(home) })
	if shared := os.Getenv("AGENTHAIL_BROWSER_TEST_BROWSERS"); shared != "" {
		if err := os.MkdirAll(shared, 0o700); err != nil {
			t.Fatal(err)
		}
		if err := os.MkdirAll(browserhost.StateDir(home), 0o700); err != nil {
			t.Fatal(err)
		}
		if err := os.Symlink(shared, browserhost.BrowsersDir(home)); err != nil {
			t.Fatal(err)
		}
	}
	launch := browserhost.Launch{Node: testnode.Path(t), Script: filepath.Join(testnode.BrowserHost(t), "host.mjs"), Version: "test", Env: os.Environ()}
	manager := &browserhost.Manager{Home: home, Launch: func() (browserhost.Launch, error) { return launch, nil }}
	d.SetBrowserHost(manager)
	ctx, cancel := context.WithCancel(context.Background())
	done := make(chan struct{})
	go func() {
		defer close(done)
		manager.Run(ctx)
	}()
	t.Cleanup(func() {
		cancel()
		<-done
	})
	return manager
}

func newBrowserFixture(t *testing.T) *browserFixture {
	t.Helper()
	d, _, _, parent, child := daemonFixture(t)
	manager := runTestBrowserHost(t, d)
	page := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/long" {
			fmt.Fprint(w, `<!doctype html><title>Long</title><ul>`)
			for i := range 600 {
				fmt.Fprintf(w, `<li><a href="#%d">"quoted" <item> & %d</a> <button>Buy %d</button></li>`, i, i, i)
			}
			fmt.Fprint(w, `</ul>`)
			return
		}
		fmt.Fprint(w, `<!doctype html><title>Counter</title><button onclick="out.textContent='pressed'">Press</button><p id="out">waiting</p>`)
	}))
	t.Cleanup(page.Close)
	server := mcpServer(t, d)
	token := issueMCPToken(t, d, parent)
	return &browserFixture{d: d, host: manager, server: server, page: page.URL, parent: mcpSession(t, server, token), child: mcpSession(t, server, issueMCPToken(t, d, child)), token: token}
}

func browse(t *testing.T, session *mcp.ClientSession, args map[string]any) map[string]any {
	t.Helper()
	out, refused := callMCP(t, session, "agenthail_browser", args)
	if refused {
		t.Fatalf("agenthail_browser %v: %v", args, out)
	}
	return out
}

func tabIDs(out map[string]any) []string {
	var ids []string
	for _, entry := range out["tabs"].([]any) {
		ids = append(ids, entry.(map[string]any)["tab"].(string))
	}
	return ids
}

func eventually(t *testing.T, what string, check func() bool) {
	t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()
	if err := poll.Until(ctx, 50*time.Millisecond, func() (bool, error) { return check(), nil }); err != nil {
		t.Fatalf("%s: %v", what, err)
	}
}

func TestAnAgentsTabOutlivesItsTurnStaysPrivateAndClosesWhenTheSessionIsArchived(t *testing.T) {
	f := newBrowserFixture(t)
	eventually(t, "the browser host answers", func() bool { return f.host.Status().State != browserhost.StateUnavailable })
	opened := browse(t, f.parent, map[string]any{"action": "open", "url": f.page})
	tab := opened["tab"].(string)
	if opened["title"] != "Counter" || !strings.Contains(opened["next"].(string), "snapshot") {
		t.Fatalf("open = %v", opened)
	}
	snapshot := browse(t, f.parent, map[string]any{"action": "snapshot", "tab": tab})["snapshot"].(string)
	ref := regexp.MustCompile(`button "Press" \[ref=(\w+)\]`).FindStringSubmatch(snapshot)
	if ref == nil {
		t.Fatalf("no button ref in %s", snapshot)
	}
	browse(t, f.parent, map[string]any{"action": "act", "tab": tab, "kind": "click", "ref": ref[1]})

	nextTurn := mcpSession(t, f.server, f.token)
	if snapshot := browse(t, nextTurn, map[string]any{"action": "snapshot", "tab": tab})["snapshot"].(string); !strings.Contains(snapshot, "pressed") {
		t.Fatalf("the tab lost its page between turns: %s", snapshot)
	}
	if ids := tabIDs(browse(t, f.child, map[string]any{"action": "list"})); len(ids) != 0 {
		t.Fatalf("another session lists %v", ids)
	}
	if code := refusalCode(t, f.child, "agenthail_browser", map[string]any{"action": "snapshot", "tab": tab}); code != "not_found" {
		t.Fatalf("another session's snapshot: code %q", code)
	}
	if status := f.host.Status(); !status.Running {
		t.Fatalf("status after open = %+v", status)
	}

	if response := runDashboardAction(t, f.d, `{"action":"session-archive","sessionId":"from"}`); response.Code != http.StatusOK {
		t.Fatalf("archive = %d %s", response.Code, response.Body)
	}
	eventually(t, "archiving closes the session's tabs", func() bool {
		var listed map[string]any
		err := f.host.Client().Call(t.Context(), "tabs.list", map[string]any{"owner": "from"}, &listed)
		return err == nil && len(tabIDs(listed)) == 0
	})
}

func TestAFinishedLedgerCheckerLeavesNoBrowserTabsOpen(t *testing.T) {
	f := newBrowserFixture(t)
	eventually(t, "the browser host answers", func() bool { return f.host.Status().State != browserhost.StateUnavailable })
	browse(t, f.child, map[string]any{"action": "open", "url": f.page})
	f.d.endChecker(t.Context(), "to")
	eventually(t, "ending the checker closes its tabs", func() bool {
		var listed map[string]any
		err := f.host.Client().Call(t.Context(), "tabs.list", map[string]any{"owner": "to"}, &listed)
		return err == nil && len(tabIDs(listed)) == 0
	})
}

func TestAfterTheBrowserHostRestartsASessionsTabsAreGoneAndOpenWorksAgain(t *testing.T) {
	f := newBrowserFixture(t)
	eventually(t, "the browser host answers", func() bool { return f.host.Status().State != browserhost.StateUnavailable })
	tab := browse(t, f.parent, map[string]any{"action": "open", "url": f.page})["tab"].(string)
	hello, err := f.host.Client().Hello(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	if err := syscall.Kill(hello.PID, syscall.SIGKILL); err != nil {
		t.Fatal(err)
	}
	// The new host is spawned only after the old one is marked down, so a
	// status that is not unavailable once it answers comes from its readiness.
	eventually(t, "a new browser host is ready", func() bool {
		next, err := f.host.Client().Hello(t.Context())
		return err == nil && next.PID != hello.PID && f.host.Status().State != browserhost.StateUnavailable
	})
	if ids := tabIDs(browse(t, f.parent, map[string]any{"action": "list"})); len(ids) != 0 {
		t.Fatalf("tabs after the restart: %v", ids)
	}
	if code := refusalCode(t, f.parent, "agenthail_browser", map[string]any{"action": "snapshot", "tab": tab}); code != "not_found" {
		t.Fatalf("the old tab id: code %q", code)
	}
	reopened := browse(t, f.parent, map[string]any{"action": "open", "url": f.page})
	if reopened["tab"] == tab || reopened["title"] != "Counter" {
		t.Fatalf("open after the restart = %v", reopened)
	}
}

func TestASnapshotOfALongPageReturnsAnExcerptAndTheFileThatHoldsAllOfIt(t *testing.T) {
	f := newBrowserFixture(t)
	eventually(t, "the browser host answers", func() bool { return f.host.Status().State != browserhost.StateUnavailable })
	tab := browse(t, f.parent, map[string]any{"action": "open", "url": f.page + "/long"})["tab"].(string)
	taken := browse(t, f.parent, map[string]any{"action": "snapshot", "tab": tab})
	file, _ := taken["file"].(string)
	whole, err := os.ReadFile(file)
	if err != nil || taken["truncated"] != true || !strings.Contains(taken["full"].(string), file) {
		t.Fatalf("snapshot = %v, file err %v", taken, err)
	}
	if len(whole) <= mcpOutputLimit || !strings.Contains(string(whole), `button "Buy 599"`) || !strings.HasPrefix(string(whole), taken["snapshot"].(string)) {
		t.Fatalf("the file holds %d bytes; want the whole tree, beginning with the excerpt", len(whole))
	}

	shot := browse(t, f.parent, map[string]any{"action": "screenshot", "tab": tab, "fullPage": true})
	if png, err := os.ReadFile(shot["file"].(string)); err != nil || !bytes.HasPrefix(png, []byte("\x89PNG")) || shot["height"].(float64) <= 720 {
		t.Fatalf("screenshot = %v, err %v", shot, err)
	}
	if code := refusalCode(t, f.child, "agenthail_browser", map[string]any{"action": "screenshot", "tab": tab}); code != "not_found" {
		t.Fatalf("another session's screenshot: code %q", code)
	}
}

func TestTextAndLinksFitTheResultAndAScreenshotIsSavedOnlyInsideTheSessionsFolders(t *testing.T) {
	f := newBrowserFixture(t)
	eventually(t, "the browser host answers", func() bool { return f.host.Status().State != browserhost.StateUnavailable })
	real, outside := t.TempDir(), t.TempDir()
	work := filepath.Join(t.TempDir(), "work")
	if err := os.Symlink(real, work); err != nil {
		t.Fatal(err)
	}
	if resolved, err := filepath.EvalSymlinks(real); err != nil {
		t.Fatal(err)
	} else {
		real = resolved
	}
	session, err := f.d.Registry.Session("from")
	if err != nil {
		t.Fatal(err)
	}
	session.Cwd = work
	if err := f.d.Registry.RecordObservedSession(*session); err != nil {
		t.Fatal(err)
	}
	tab := browse(t, f.parent, map[string]any{"action": "open", "url": f.page + "/long"})["tab"].(string)
	text := browse(t, f.parent, map[string]any{"action": "text", "tab": tab})
	if whole, err := os.ReadFile(text["file"].(string)); err != nil || text["truncated"] != true || !strings.Contains(string(whole), "Buy 599") {
		t.Fatalf("text = %v, file err %v", text["full"], err)
	}
	if code := refusalCode(t, f.parent, "agenthail_browser", map[string]any{"action": "snapshot", "tab": tab, "depth": 0}); code != "invalid" {
		t.Fatalf("snapshot depth 0: code %q", code)
	}
	shallow := browse(t, f.parent, map[string]any{"action": "snapshot", "tab": tab, "depth": 1})
	if tree, _ := shallow["snapshot"].(string); shallow["file"] != nil || shallow["truncated"] != false || shallow["lines"] != float64(601) || strings.Count(tree, "- listitem") != 600 || strings.Contains(tree, "link ") {
		t.Fatalf("snapshot depth 1: %v lines, file %v, want the list and its 600 items whole, without their links or a file", shallow["lines"], shallow["file"])
	}
	links := browse(t, f.parent, map[string]any{"action": "links", "tab": tab})
	if !strings.HasPrefix(links["links"].(string), `["quoted" & 0](`+f.page+`/long#0)`) {
		t.Fatalf("links begin %.120q", links["links"])
	}

	saved := filepath.Join(work, "page.png")
	browse(t, f.parent, map[string]any{"action": "evaluate", "tab": tab, "expression": "alert('wait')"})
	for _, args := range []map[string]any{{"action": "screenshot", "tab": tab}, {"action": "screenshot", "tab": tab, "path": saved}} {
		if code := refusalCode(t, f.parent, "agenthail_browser", args); code != "dialog_open" {
			t.Fatalf("%v while a dialog is open: code %q", args, code)
		}
	}
	browse(t, f.parent, map[string]any{"action": "dialog", "tab": tab, "accept": true})
	shot := browse(t, f.parent, map[string]any{"action": "screenshot", "tab": tab, "path": saved})
	if png, err := os.ReadFile(saved); err != nil || shot["path"] != filepath.Join(real, "page.png") || !bytes.HasPrefix(png, []byte("\x89PNG")) {
		t.Fatalf("screenshot = %v, err %v", shot, err)
	}
	if err := os.Symlink(outside, filepath.Join(work, "out")); err != nil {
		t.Fatal(err)
	}
	for path, want := range map[string]string{
		saved:                                  "exists",
		filepath.Join(outside, "page.png"):     "out_of_scope",
		filepath.Join(work, "out", "page.png"): "out_of_scope",
		filepath.Join(work, "none", "a.png"):   "invalid",
		"page.png":                             "invalid",
		filepath.Join(work, "page.jpg"):        "invalid",
	} {
		if code := refusalCode(t, f.parent, "agenthail_browser", map[string]any{"action": "screenshot", "tab": tab, "path": path}); code != want {
			t.Errorf("screenshot to %s: code %q, want %q", path, code, want)
		}
	}
	if entries, _ := os.ReadDir(outside); len(entries) != 0 {
		t.Fatalf("a screenshot was written outside the session's folders: %v", entries)
	}
}

func TestAnAgentRunsJavaScriptOnlyInItsOwnTabAndWaitsForASelectorOrAnExpression(t *testing.T) {
	f := newBrowserFixture(t)
	eventually(t, "the browser host answers", func() bool { return f.host.Status().State != browserhost.StateUnavailable })
	tab := browse(t, f.parent, map[string]any{"action": "open", "url": f.page})["tab"].(string)
	evaluate := func(args map[string]any) map[string]any {
		t.Helper()
		args["action"], args["tab"] = "evaluate", tab
		return browse(t, f.parent, args)
	}

	if out := evaluate(map[string]any{"expression": "document.title"}); out["result"] != "Counter" {
		t.Fatalf("evaluate = %v", out)
	}
	snapshot := browse(t, f.parent, map[string]any{"action": "snapshot", "tab": tab})["snapshot"].(string)
	ref := regexp.MustCompile(`button "Press" \[ref=(\w+)\]`).FindStringSubmatch(snapshot)
	if ref == nil {
		t.Fatalf("no button ref in %s", snapshot)
	}
	if out := evaluate(map[string]any{"expression": "element => element.textContent", "ref": ref[1]}); out["result"] != "Press" {
		t.Fatalf("evaluate with a ref = %v", out)
	}

	later := `setTimeout(() => { out.innerHTML = '<b id="late">late</b>'; window.late = true }, 300); 1`
	for _, until := range []map[string]any{{"selector": "#late"}, {"expression": "window.late === true"}, {"expression": "() => window.late"}} {
		evaluate(map[string]any{"expression": "out.innerHTML = ''; window.late = false; " + later})
		until["action"], until["tab"], until["seconds"] = "wait", tab, 10
		browse(t, f.parent, until)
		if out := evaluate(map[string]any{"expression": "out.textContent"}); out["result"] != "late" {
			t.Fatalf("after waiting for %v the page reads %v", until, out["result"])
		}
	}

	long := evaluate(map[string]any{"expression": "'<'.repeat(20000) + 'end'"})
	if whole, err := os.ReadFile(long["file"].(string)); err != nil || long["truncated"] != true || len(whole) != 20003 {
		t.Fatalf("a long result: truncated %v, file of %d bytes, err %v", long["truncated"], len(whole), err)
	}
	if head := long["result"].(string); !strings.HasPrefix(head, strings.Repeat("<", 1000)) || !strings.HasSuffix(head, "…") {
		t.Fatalf("a long one-line result begins %.20q and ends %q", head, head[max(len(head)-8, 0):])
	}

	for expression, want := range map[string]string{
		"new Promise(() => {})":         "timeout",
		"for (;;) {}":                   "timeout",
		"(() => { throw Error('no') })": "evaluate_failed",
		" ":                             "invalid",
	} {
		if code := refusalCode(t, f.parent, "agenthail_browser", map[string]any{"action": "evaluate", "tab": tab, "expression": expression, "seconds": 1}); code != want {
			t.Errorf("evaluate %s: code %q, want %q", expression, code, want)
		}
	}
	if out := evaluate(map[string]any{"expression": "document.title"}); out["result"] != "Counter" {
		t.Fatalf("the tab after a stuck script = %v", out)
	}
	if code := refusalCode(t, f.parent, "agenthail_browser", map[string]any{"action": "wait", "tab": tab, "expression": "() => { for (;;) {} }", "seconds": 1}); code != "timeout" {
		t.Fatalf("a wait that never returns: code %q", code)
	}
	if code := refusalCode(t, f.parent, "agenthail_browser", map[string]any{"action": "act", "tab": tab, "kind": "click", "ref": "e999"}); code != "stale_ref" {
		t.Fatalf("a click on an old ref: code %q", code)
	}
	evaluate(map[string]any{"expression": "out.innerHTML = '<input id=field>'; field.focus(); 1"})
	browse(t, f.parent, map[string]any{"action": "act", "tab": tab, "kind": "type", "text": "typed"})
	if out := evaluate(map[string]any{"expression": "field.value"}); out["result"] != "typed" {
		t.Fatalf("typing into the focused element = %v", out["result"])
	}
	if code := refusalCode(t, f.child, "agenthail_browser", map[string]any{"action": "evaluate", "tab": tab, "expression": "1"}); code != "not_found" {
		t.Fatalf("another session's evaluate: code %q", code)
	}
}

func TestAScriptThatADialogInterruptsIsStillStopped(t *testing.T) {
	f := newBrowserFixture(t)
	eventually(t, "the browser host answers", func() bool { return f.host.Status().State != browserhost.StateUnavailable })
	tab := browse(t, f.parent, map[string]any{"action": "open", "url": f.page})["tab"].(string)
	waiting := browse(t, f.parent, map[string]any{"action": "wait", "tab": tab, "expression": "() => { confirm('Go?'); for (;;) {} }", "seconds": 1})
	if dialog, _ := waiting["dialog"].(map[string]any); dialog["message"] != "Go?" {
		t.Fatalf("a wait that opens a dialog = %v", waiting)
	}
	browse(t, f.parent, map[string]any{"action": "dialog", "tab": tab, "accept": true})
	eventually(t, "the tab answers again", func() bool {
		result, err := f.parent.CallTool(context.Background(), &mcp.CallToolParams{Name: "agenthail_browser", Arguments: map[string]any{"action": "evaluate", "tab": tab, "expression": "document.title", "seconds": 1}})
		return err == nil && !result.IsError
	})
}

func TestAListOfTabsWithLongAddressesFitsTheResult(t *testing.T) {
	f := newBrowserFixture(t)
	eventually(t, "the browser host answers", func() bool { return f.host.Status().State != browserhost.StateUnavailable })
	long := f.page + "/?" + strings.Repeat("q", 1900)
	var opened []string
	for range 10 {
		opened = append(opened, browse(t, f.parent, map[string]any{"action": "open", "url": long})["tab"].(string))
	}
	listed := browse(t, f.parent, map[string]any{"action": "list"})
	tabs := listed["tabs"].([]any)
	if len(tabs) != len(opened) || listed["omitted"] != nil {
		t.Fatalf("%d of %d tabs are listed, omitted %v", len(tabs), len(opened), listed["omitted"])
	}
	for i, tab := range tabs {
		entry := tab.(map[string]any)
		if entry["tab"] != opened[i] || entry["title"] != "Counter" || !strings.HasPrefix(entry["url"].(string), f.page+"/?qqq") {
			t.Errorf("tab %d = %v", i, entry)
		}
	}
}

func TestTheDaemonOutwaitsTheBrowserHost(t *testing.T) {
	for _, input := range []mcpBrowserInput{{Action: "wait"}, {Action: "evaluate"}, {Action: "evaluate", Seconds: 300}} {
		input.Tab = "t1"
		params, timeout, err := browserCall("from", input)
		if err != nil {
			t.Fatal(err)
		}
		if host := time.Duration(params["timeoutMs"].(int)) * time.Millisecond; host != 30*time.Second || timeout < host+20*time.Second {
			t.Errorf("%s for %d seconds: the host has %s and the daemon %s", input.Action, input.Seconds, host, timeout)
		}
	}
}
