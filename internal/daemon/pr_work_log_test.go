package daemon

import (
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/modelcontextprotocol/go-sdk/mcp"
	"github.com/zm2231/agenthail/internal/github"
	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/registry"
)

func TestAPullRequestIsLoggedOnlyToTheItemItIsFor(t *testing.T) {
	d, r, _ := ledgerDaemon(t)
	path := plainFolder(t)
	addFolderProject(t, d, path)
	key := ledgerKeyAt(t, r, path)
	store := d.ledgerStore()
	if err := store.Enable(key, ledger.AttachEachPrompt); err != nil {
		t.Fatal(err)
	}
	worker := folderSession(t, r, "worker", path)
	solo := folderSession(t, r, "solo", path)
	work := func(req ledger.WorkRequest) ledger.WorkResult {
		t.Helper()
		req.ProjectKey = key
		result, err := store.Work(req, time.Now())
		if err != nil {
			t.Fatal(err)
		}
		return result
	}
	claim := func(session, text string) string {
		t.Helper()
		item := work(ledger.WorkRequest{SessionID: session, Action: ledger.WorkAdd, Text: text}).Item.ID
		work(ledger.WorkRequest{SessionID: session, Action: ledger.WorkClaim, ItemID: item})
		return item
	}
	login, test := claim("worker", "fix the login"), claim("worker", "add the test")
	only := claim("solo", "fix the logout")

	fixRef, soloRef := github.Ref{Repo: acmeApp, Number: 42}, github.Ref{Repo: acmeApp, Number: 43}
	fake := &fakeGitHub{prs: map[github.Ref]github.PullRequest{fixRef: acmePR(42, "Fix the login"), soloRef: acmePR(43, "Fix the logout")}}
	d.github = fake
	server := mcpServer(t, d)
	workerMCP, soloMCP := mcpSession(t, server, issueMCPToken(t, d, worker)), mcpSession(t, server, issueMCPToken(t, d, solo))
	link := func(session *mcp.ClientSession, args map[string]any) (item, from string) {
		t.Helper()
		out, refused := callMCP(t, session, "agenthail_pr", args)
		if refused {
			t.Fatalf("link %v: %v", args, out)
		}
		prs, _ := out["prs"].([]any)
		if len(prs) != 1 {
			t.Fatalf("link %v answered %v", args, out)
		}
		pr, _ := prs[0].(map[string]any)
		item, _ = pr["item"].(string)
		from, _ = pr["itemFrom"].(string)
		return item, from
	}

	logs := func(item string) []string {
		t.Helper()
		board, err := store.Board(key)
		if err != nil {
			t.Fatal(err)
		}
		w, _ := board.WorkItem(item)
		var out []string
		for _, e := range w.Timeline {
			if e.Kind == "log" {
				if e.Actor != w.Assignee || e.LogType != "progress" || e.Source != ledger.WorkSourcePRItem {
					t.Errorf("%s log %+v is not the watcher's progress for its holder", item, e)
				}
				out = append(out, e.Text)
			}
		}
		return out
	}

	if item, from := link(workerMCP, map[string]any{"action": "link", "pr": fixRef.URL(), "clientRequestId": "l1"}); item != "" || from != "" {
		t.Fatalf("a link naming no item with two in progress is for %q (%q)", item, from)
	}
	if got := append(logs(login), logs(test)...); len(got) != 0 {
		t.Fatalf("a session with two items in progress linked a pull request naming neither; logged %q", got)
	}
	if code := refusalCode(t, workerMCP, "agenthail_pr", map[string]any{"action": "link", "pr": fixRef.URL(), "item": only, "clientRequestId": "l2"}); code != "invalid" {
		t.Fatalf("naming an item another session holds = %q", code)
	}
	if item, from := link(workerMCP, map[string]any{"action": "link", "pr": fixRef.URL(), "item": login, "clientRequestId": "l3"}); item != login || from != registry.PRItemNamed {
		t.Fatalf("a link naming %s is for %q (%q)", login, item, from)
	}
	if item, from := link(soloMCP, map[string]any{"action": "link", "pr": soloRef.URL(), "clientRequestId": "s1"}); item != only || from != registry.PRItemOnlyInProgress {
		t.Fatalf("a link from a session with one item in progress is for %q (%q)", item, from)
	}

	for _, ref := range []github.Ref{fixRef, soloRef} {
		merged := openStatus(ref, "abc123")
		merged.State = "merged"
		fake.setStatus(merged)
	}
	linked := make(chan struct{})
	fake.duringRead = func() {
		fake.duringRead = nil
		go func() {
			defer close(linked)
			result, err := workerMCP.CallTool(t.Context(), callParams("agenthail_pr", map[string]any{"action": "link", "pr": fixRef.URL(), "item": test, "clientRequestId": "l4"}))
			if err != nil || result.IsError {
				t.Errorf("naming %s on the linked pull request: %v %+v", test, err, result)
			}
		}()
		for deadline := time.Now().Add(10 * time.Second); ; time.Sleep(time.Millisecond) {
			if pr, _, err := r.SessionPR(worker.ID, acmeApp.String(), 42); err == nil && pr.ItemID == test {
				return
			}
			if time.Now().After(deadline) {
				t.Errorf("naming %s on the linked pull request was not recorded", test)
				return
			}
		}
	}
	if err := d.prs.Watch(t.Context(), time.Now()); err != nil {
		t.Fatal(err)
	}
	<-linked
	if err := d.prs.Watch(t.Context(), time.Now()); err != nil {
		t.Fatal(err)
	}
	for item, want := range map[string][]string{
		login: {"PR opened: " + fixRef.URL(), "PR unlinked: " + fixRef.URL()},
		test:  {"PR opened: " + fixRef.URL(), "PR merged: " + fixRef.URL()},
		only:  {"PR opened: " + soloRef.URL(), "PR merged: " + soloRef.URL()},
	} {
		if got := logs(item); !slices.Equal(got, want) {
			t.Errorf("%s logs %q, want %q", item, got, want)
		}
	}

	itemOn := func(id string) []ledgerPagePR {
		t.Helper()
		board, err := store.Board(key)
		if err != nil {
			t.Fatal(err)
		}
		w, _ := board.WorkItem(id)
		return itemPRs(w, d.linkedPRs())
	}
	if prs := itemOn(login); len(prs) != 0 {
		t.Errorf("the item the pull request was moved off still shows %+v", prs)
	}
	if prs := itemOn(test); len(prs) != 1 || prs[0].URL != fixRef.URL() || prs[0].State != "merged" {
		t.Errorf("the item the pull request was moved to shows %+v", prs)
	}

	gone := func(item string) (ledger.WorkResult, error) {
		return store.Work(ledger.WorkRequest{ProjectKey: key, SessionID: "solo", Action: ledger.WorkTakeover, ItemID: item, Reason: "its holder is gone",
			Takeover: &ledger.Takeover{Then: ledger.TakeoverDone, Holder: "worker", Verdict: ledger.HolderGone}}, time.Now())
	}
	if _, err := gone(login); err == nil || !strings.Contains(err.Error(), "PR merged") {
		t.Fatalf("finishing the item the pull request was moved off before it merged = %v", err)
	}
	if done, err := gone(test); err != nil || done.Item.State != ledger.WorkDone {
		t.Fatalf("finishing the item the merged pull request was for = %+v, %v", done.Item, err)
	}
}

func TestAPullRequestOnAnItemReadsAsItsLatestWatcherLine(t *testing.T) {
	d, r, _ := ledgerDaemon(t)
	path := plainFolder(t)
	addFolderProject(t, d, path)
	key := ledgerKeyAt(t, r, path)
	store := d.ledgerStore()
	if err := store.Enable(key, ledger.AttachEachPrompt); err != nil {
		t.Fatal(err)
	}
	worker := folderSession(t, r, "worker", path)
	item := work(t, store, ledger.WorkRequest{ProjectKey: key, SessionID: "worker", Action: ledger.WorkAdd, Text: "fix the login"})
	work(t, store, ledger.WorkRequest{ProjectKey: key, SessionID: "worker", Action: ledger.WorkClaim, ItemID: item.ID})

	ref := github.Ref{Repo: acmeApp, Number: 42}
	fake := &fakeGitHub{prs: map[github.Ref]github.PullRequest{ref: acmePR(42, "Fix the login")}}
	d.github = fake
	session := mcpSession(t, mcpServer(t, d), issueMCPToken(t, d, worker))
	requests := 0
	pr := func(action string) {
		t.Helper()
		requests++
		if out, refused := callMCP(t, session, "agenthail_pr", map[string]any{"action": action, "pr": ref.URL(), "clientRequestId": strconv.Itoa(requests)}); refused {
			t.Fatalf("%s: %v", action, out)
		}
	}
	now := time.Now()
	githubHas := func(state string) {
		status := openStatus(ref, "abc123")
		status.State = state
		fake.setStatus(status)
		pull := acmePR(42, "Fix the login")
		pull.State = state
		fake.mu.Lock()
		fake.prs[ref] = pull
		fake.mu.Unlock()
	}
	read := func(state string) {
		t.Helper()
		githubHas(state)
		now = now.Add(time.Minute)
		if err := d.prs.Watch(t.Context(), now); err != nil {
			t.Fatal(err)
		}
	}
	shown := func(step string, lines int, want ...string) {
		t.Helper()
		board, err := store.Board(key)
		if err != nil {
			t.Fatal(err)
		}
		w, _ := board.WorkItem(item.ID)
		var logged []string
		for _, e := range w.Timeline {
			if e.Kind == "log" {
				logged = append(logged, e.Text)
			}
		}
		if len(logged) != lines {
			t.Errorf("after %s the item logs %q, want %d lines", step, logged, lines)
		}
		var states []string
		for _, pr := range itemPRs(w, d.linkedPRs()) {
			states = append(states, pr.State)
		}
		if !slices.Equal(states, want) {
			t.Errorf("after %s the item's PRs read %q, want %q", step, states, want)
		}
		if got := w.Phase; want == nil && got != ledger.PhaseBuild || slices.Equal(want, []string{"open"}) && got != ledger.PhaseReview {
			t.Errorf("after %s the item is in phase %q", step, got)
		}
	}

	pr("link")
	shown("the link", 1, "open")
	read("closed")
	shown("a read of it closed", 2, "closed")
	pr("watch")
	read("open")
	shown("a read of it reopened", 3, "open")
	read("closed")
	shown("a read of it closed again", 4, "closed")
	pr("unlink")
	shown("the unlink", 5)
	githubHas("open")
	pr("link")
	shown("a relink of it reopened", 6, "open")
	read("open")
	shown("a read after the relink", 6, "open")

	for i, state := range []string{"closed", "merged"} {
		pr("unlink")
		githubHas(state)
		pr("link")
		shown("a late link of it "+state, 8+2*i, state)
	}
}
