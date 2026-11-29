package daemon

import (
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/github"
	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

// twoLedgers is a session in acme/app's repository that also holds, through a
// grant, beta/app's ledger, where item ids are numbered the same way.
type twoLedgers struct {
	d                 *Daemon
	store             *ledger.Store
	worker            surface.Session
	homeKey, otherKey string
}

func newTwoLedgers(t *testing.T) twoLedgers {
	t.Helper()
	d, r, _ := ledgerDaemon(t)
	home, other := widgetRepo(t, "https://github.com/acme/app.git"), widgetRepo(t, "https://github.com/beta/app.git")
	addFolderProject(t, d, home)
	addFolderProject(t, d, other)
	f := twoLedgers{d: d, store: d.ledgerStore(), homeKey: ledgerKeyAt(t, r, home), otherKey: ledgerKeyAt(t, r, other)}
	for _, key := range []string{f.homeKey, f.otherKey} {
		if err := f.store.Enable(key, ledger.AttachEachPrompt); err != nil {
			t.Fatal(err)
		}
	}
	f.worker = folderSession(t, r, "worker", home)
	if err := f.store.GrantSession(f.otherKey, "worker"); err != nil {
		t.Fatal(err)
	}
	return f
}

// claimBoth gives the worker an item with the same id on each ledger, and
// blocks the one on its own ledger so the other is its only one in progress.
func (f twoLedgers) claimBoth(t *testing.T, text string) string {
	t.Helper()
	home := work(t, f.store, ledger.WorkRequest{ProjectKey: f.homeKey, SessionID: "worker", Action: ledger.WorkAdd, Text: text})
	other := work(t, f.store, ledger.WorkRequest{ProjectKey: f.otherKey, SessionID: "worker", Action: ledger.WorkAdd, Text: text})
	if home.ID != other.ID {
		t.Fatalf("the two ledgers numbered their items %s and %s", home.ID, other.ID)
	}
	work(t, f.store, ledger.WorkRequest{ProjectKey: f.homeKey, SessionID: "worker", Action: ledger.WorkClaim, ItemID: home.ID})
	work(t, f.store, ledger.WorkRequest{ProjectKey: f.otherKey, SessionID: "worker", Action: ledger.WorkClaim, ItemID: home.ID})
	work(t, f.store, ledger.WorkRequest{ProjectKey: f.homeKey, SessionID: "worker", Action: ledger.WorkBlock, ItemID: home.ID, Reason: "waiting"})
	return home.ID
}

func (f twoLedgers) logs(t *testing.T, key, id string) []string {
	t.Helper()
	board, err := f.store.Board(key)
	if err != nil {
		t.Fatal(err)
	}
	item, _ := board.WorkItem(id)
	var out []string
	for _, e := range item.Timeline {
		if e.Kind == "log" && e.Actor == "worker" {
			out = append(out, e.Text)
		}
	}
	return out
}

func TestAPullRequestIsLoggedOnlyToItsItemsLedgerWhenAnotherLedgerHasTheSameID(t *testing.T) {
	f := newTwoLedgers(t)
	id := f.claimBoth(t, "fix the login")
	implicit, named := github.Ref{Repo: acmeApp, Number: 42}, github.Ref{Repo: acmeApp, Number: 43}
	fake := &fakeGitHub{prs: map[github.Ref]github.PullRequest{implicit: acmePR(42, "Fix the login"), named: acmePR(43, "Fix the logout")}}
	f.d.github = fake
	session := mcpSession(t, mcpServer(t, f.d), issueMCPToken(t, f.d, f.worker))
	link := func(args map[string]any) map[string]any {
		t.Helper()
		out, refused := callMCP(t, session, "agenthail_pr", args)
		if refused {
			t.Fatalf("link %v: %v", args, out)
		}
		prs, _ := out["prs"].([]any)
		for _, pr := range prs {
			if view, _ := pr.(map[string]any); view["url"] == args["pr"] {
				return view
			}
		}
		t.Fatalf("link %v answered %v", args, out)
		return nil
	}

	if view := link(map[string]any{"action": "link", "pr": implicit.URL(), "clientRequestId": "l1"}); view["item"] != id || view["itemLedger"] != f.otherKey {
		t.Fatalf("the pull request is shown for %v on %v, want %s on %s", view["item"], view["itemLedger"], id, f.otherKey)
	}
	if code := refusalCode(t, session, "agenthail_pr", map[string]any{"action": "link", "pr": named.URL(), "item": id, "clientRequestId": "l2"}); code != "invalid" {
		t.Fatalf("naming %s, held on two ledgers, without its project = %q", id, code)
	}
	if view := link(map[string]any{"action": "link", "pr": named.URL(), "item": id, "project": f.homeKey, "clientRequestId": "l3"}); view["item"] != id || view["itemLedger"] != f.homeKey {
		t.Fatalf("naming %s on %s shows %v on %v", id, f.homeKey, view["item"], view["itemLedger"])
	}

	for _, ref := range []github.Ref{implicit, named} {
		merged := openStatus(ref, "abc123")
		merged.State = "merged"
		fake.setStatus(merged)
	}
	if err := f.d.prs.Watch(t.Context(), time.Now()); err != nil {
		t.Fatal(err)
	}
	for key, url := range map[string]string{f.otherKey: implicit.URL(), f.homeKey: named.URL()} {
		if got, want := f.logs(t, key, id), []string{"PR opened: " + url, "PR merged: " + url}; !slices.Equal(got, want) {
			t.Errorf("%s on %s logs %q, want %q", id, key, got, want)
		}
	}
}

func TestPullRequestsLinkedToAnItemByIDAloneAreKeyedToItsLedgerOrUntied(t *testing.T) {
	f := newTwoLedgers(t)
	shared := f.claimBoth(t, "fix the login")
	alone := work(t, f.store, ledger.WorkRequest{ProjectKey: f.otherKey, SessionID: "worker", Action: ledger.WorkAdd, Text: "fix the logout"}).ID
	work(t, f.store, ledger.WorkRequest{ProjectKey: f.otherKey, SessionID: "worker", Action: ledger.WorkClaim, ItemID: alone})
	betaApp := github.Repo{Host: "github.com", Owner: "beta", Name: "app"}
	gammaApp := github.Repo{Host: "github.com", Owner: "gamma", Name: "app"}
	only, byRepo, ambiguous := github.Ref{Repo: acmeApp, Number: 1}, github.Ref{Repo: betaApp, Number: 2}, github.Ref{Repo: gammaApp, Number: 3}
	unkeyed := map[github.Ref]string{only: alone, byRepo: shared, ambiguous: shared}
	for ref, item := range unkeyed {
		if _, err := f.d.Registry.LinkPR(registry.SessionPR{SessionID: "worker", Repo: ref.Repo.String(), Number: ref.Number, URL: ref.URL(), Source: registry.PRSourceAgent, State: "open", ItemID: item, ItemFrom: registry.PRItemNamed}, true, time.Now()); err != nil {
			t.Fatal(err)
		}
		if _, err := f.d.Registry.WriteDB().Exec(`INSERT INTO session_pr_items_unkeyed(session_id,repo,number) VALUES(?,?,?)`, "worker", ref.Repo.String(), ref.Number); err != nil {
			t.Fatal(err)
		}
	}

	f.d.keyPRItems()

	for ref, want := range map[github.Ref][2]string{only: {f.otherKey, alone}, byRepo: {f.otherKey, shared}, ambiguous: {"", ""}} {
		pr, _, err := f.d.Registry.SessionPR("worker", ref.Repo.String(), ref.Number)
		if err != nil {
			t.Fatal(err)
		}
		if got := [2]string{pr.ItemLedger, pr.ItemID}; got != want {
			t.Errorf("%s is for %q, want %q", ref.URL(), got, want)
		}
	}
	for _, key := range []string{f.homeKey, f.otherKey} {
		got := f.logs(t, key, shared)
		if len(got) != 2 || got[0] != "PR unlinked: "+ambiguous.URL() || !strings.Contains(got[1], "agenthail pr link "+ambiguous.URL()+" --item "+shared+" --project "+key) {
			t.Errorf("%s on %s, one of two the untied pull request could be for, logs %q", shared, key, got)
		}
	}
	if left, err := f.d.Registry.UnkeyedPRItems(); err != nil || len(left) != 0 {
		t.Fatalf("after the pass %d pull requests are still unkeyed (%v)", len(left), err)
	}
}
