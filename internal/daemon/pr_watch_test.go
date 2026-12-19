package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/daemon/prwatch"
	"github.com/zm2231/agenthail/internal/github"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/worktree"
)

func linkWatched(t *testing.T, r *registry.Registry, session string, number int) github.Ref {
	t.Helper()
	ref := github.Ref{Repo: acmeApp, Number: number}
	if _, err := r.LinkPR(registry.SessionPR{SessionID: session, Repo: acmeApp.String(), Number: number, URL: ref.URL(), Source: registry.PRSourceAgent}, true, time.Now()); err != nil {
		t.Fatal(err)
	}
	return ref
}

func wakesFor(t *testing.T, r *registry.Registry, session string) []string {
	t.Helper()
	rows, err := r.ListQueue(true, nil)
	if err != nil {
		t.Fatal(err)
	}
	var out []string
	for _, row := range rows {
		if row.SessionID == session {
			out = append(out, row.Message)
		}
	}
	return out
}

func openStatus(ref github.Ref, head string, checks ...github.Check) github.Status {
	return github.Status{Ref: ref, Title: "Fix the login", State: "open", HeadSHA: head, HeadRef: "ah/x", Mergeable: "mergeable", Review: "none", Checks: checks}
}

func TestAWatchedPullRequestWakesItsSessionOncePerHead(t *testing.T) {
	d, r, _, _, _ := daemonFixture(t)
	ref, other := linkWatched(t, r, "to", 42), linkWatched(t, r, "from", 43)
	fake := &fakeGitHub{viewer: "agent"}
	d.github = fake
	failing := github.Check{Name: "test", Required: true, State: github.CheckFailed}
	fake.setStatus(openStatus(ref, "aaaaaaa1111", failing))
	fake.setStatus(openStatus(other, "ccccccc3333"))
	now := time.Now()
	tick := func() {
		t.Helper()
		now = now.Add(prwatch.SweepEvery)
		if err := d.prs.Watch(t.Context(), now); err != nil {
			t.Fatal(err)
		}
	}

	tick()
	if len(fake.watchReads) != 1 || len(fake.watchReads[0]) != 2 {
		t.Fatalf("watch reads = %v, want one request for both pull requests", fake.watchReads)
	}
	wakes := wakesFor(t, r, "to")
	if len(wakes) != 1 || !strings.Contains(wakes[0], "checks failed: test.") || !strings.Contains(wakes[0], "\nHead: aaaaaaa") || !strings.Contains(wakes[0], ref.URL()) {
		t.Fatalf("wakes = %q", wakes)
	}
	tick()
	if wakes := wakesFor(t, r, "to"); len(wakes) != 1 {
		t.Fatalf("the same failure woke again: %q", wakes)
	}

	fake.setStatus(openStatus(ref, "bbbbbbb2222", failing))
	tick()
	if wakes := wakesFor(t, r, "to"); len(wakes) != 2 || !strings.Contains(wakes[1], "checks failed") || !strings.Contains(wakes[1], "\nHead: bbbbbbb") {
		t.Fatalf("a new head did not re-arm: %q", wakes)
	}

	conflicted := openStatus(ref, "bbbbbbb2222", failing)
	conflicted.Mergeable = "conflicting"
	fake.setStatus(conflicted)
	tick()
	tick()
	if wakes := wakesFor(t, r, "to"); len(wakes) != 3 || !strings.Contains(wakes[2], "it conflicts with its base branch") || !strings.Contains(wakes[2], "\nHead: bbbbbbb") {
		t.Fatalf("conflict wakes = %q", wakes)
	}
	if pr, _, _ := r.SessionPR("to", acmeApp.String(), 42); pr.Checks != "failing" || pr.Mergeable != "conflicting" || pr.HeadSHA != "bbbbbbb2222" {
		t.Fatalf("recorded %+v", pr)
	}

	if wakes := wakesFor(t, r, "from"); len(wakes) != 0 {
		t.Fatalf("a pull request with no checks woke: %q", wakes)
	}
	passed := openStatus(other, "ccccccc3333", github.Check{Name: "lint", State: github.CheckPassed})
	passed.Remarks = []github.Remark{{ID: "r1", Kind: github.RemarkReview, Author: "agent", State: "commented", At: now}}
	fake.setStatus(passed)
	tick()
	if wakes := wakesFor(t, r, "from"); len(wakes) != 1 || !strings.Contains(wakes[0], "all required checks passed") || !strings.Contains(wakes[0], "\nHead: ccccccc") || strings.Contains(wakes[0], "reviewed") {
		t.Fatalf("passing wakes = %q", wakes)
	}
}

func TestASquashMergedPullRequestSettlesItsSessionsWorktreeWithoutAWakeAndRemovesItOnceArchived(t *testing.T) {
	checkout := pushedCheckout(t)
	d, r, _, _, _ := daemonFixture(t)
	if code, answer := workAction(t, d, map[string]any{"action": "session-create", "surface": "codex", "message": "Build", "cwd": checkout, "isolation": "worktree", "alias": "builder"}); code != http.StatusCreated {
		t.Fatal(code, answer)
	}
	path := filepath.Join(checkout, worktree.Dir, "ah-builder")
	if err := os.WriteFile(filepath.Join(path, "app", "feature.go"), []byte("package main\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	gitIn(t, path, "add", ".")
	gitIn(t, path, "commit", "--quiet", "-m", "feature")
	gitIn(t, path, "push", "--quiet", "origin", "ah/builder")
	head := gitIn(t, path, "rev-parse", "HEAD")
	gitIn(t, checkout, "merge", "--quiet", "--squash", "ah/builder")
	gitIn(t, checkout, "commit", "--quiet", "-m", "squash")
	gitIn(t, checkout, "push", "--quiet", "origin", "HEAD:main")
	gitIn(t, checkout, "push", "--quiet", "origin", "--delete", "ah/builder")
	gitIn(t, checkout, "fetch", "--quiet", "--prune")
	gitIn(t, checkout, "remote", "add", "github", "https://github.com/acme/app.git")
	gitIn(t, checkout, "config", "branch.ah/builder.remote", "github")
	settleIdle(t, r, "started")
	ref := linkWatched(t, r, "started", 7)
	merged := openStatus(ref, head)
	merged.State, merged.HeadRef = "merged", "ah/builder"
	fake := &fakeGitHub{branches: map[github.Branch][]github.PullRequest{
		{Repo: acmeApp, Head: "ah/builder"}: {{Ref: ref, URL: ref.URL(), State: "merged", HeadSHA: head, HeadRef: "ah/builder", BaseRef: "main"}},
	}}
	fake.setStatus(merged)
	d.github = fake

	if err := d.prs.Watch(t.Context(), time.Now()); err != nil {
		t.Fatal(err)
	}
	if work := workOf(t, r, "started"); work.State != registry.WorkSettled || work.SettledReason != registry.WorkSettledMerged {
		t.Fatalf("work %+v", work)
	}
	d.sweepWork(t.Context(), time.Now())
	if work := workOf(t, r, "started"); work.Cleanup != registry.WorkCleanupKept || work.CleanupReason != registry.WorkKeptOpen {
		t.Fatalf("the worktree of a session that is not archived: %+v", work)
	}
	if err := r.RecordObservedSession(surface.Session{ID: "visitor", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexAppServer, Cwd: path, Status: surface.StatusIdle}); err != nil {
		t.Fatal(err)
	}
	cleaning, cancel := context.WithCancel(t.Context())
	stopped := make(chan struct{})
	go func() { d.runWorkCleans(cleaning); close(stopped) }()
	stop := sync.OnceFunc(func() { cancel(); <-stopped })
	t.Cleanup(stop)
	archive := func(id string) {
		t.Helper()
		if code, answer := workAction(t, d, map[string]any{"action": "session-archive", "sessionId": id}); code != http.StatusOK {
			t.Fatal(code, answer)
		}
	}
	archive("started")
	if work := workOf(t, r, "started"); work.Cleanup != registry.WorkCleanupKept || work.CleanupReason != registry.WorkKeptOpen {
		t.Fatalf("the worktree another open session works in: %+v", work)
	}
	archive("from")
	request := httptest.NewRequest(http.MethodGet, "/api/v1/snapshot?scope=archived&members=1&worktree=settled", nil)
	request.Header.Set("Authorization", "Bearer "+dashboardTestToken)
	response := httptest.NewRecorder()
	dashboardRouter(d).ServeHTTP(response, request)
	var view SessionViewSnapshot
	if response.Code != http.StatusOK || json.Unmarshal(response.Body.Bytes(), &view) != nil {
		t.Fatalf("status=%d body=%s", response.Code, response.Body.String())
	}
	if len(view.Sessions) != 1 || view.Sessions[0].ID != "started" || view.Sessions[0].Worktree == nil || view.Sessions[0].Worktree.CleanupReason != registry.WorkKeptOpen {
		t.Fatalf("the archived session's merged worktree is not listed to remove: %+v", view.Sessions)
	}
	archive("visitor")
	for deadline := time.Now().Add(10 * time.Second); ; time.Sleep(20 * time.Millisecond) {
		if _, err := os.Stat(path); errors.Is(err, os.ErrNotExist) {
			break
		}
		if time.Now().After(deadline) {
			t.Fatalf("archiving the last session in the squash-merged worktree did not clean it: %+v", workOf(t, r, "started"))
		}
	}
	stop()
	if len(fake.branchReads) == 0 || fake.unboundedBranchReads != 0 {
		t.Fatalf("cleanup read the branch's pull requests %d times, %d without a deadline", len(fake.branchReads), fake.unboundedBranchReads)
	}
	if wakes := wakesFor(t, r, "started"); len(wakes) != 0 {
		t.Fatalf("merging woke the session: %q", wakes)
	}
	if pr, _, _ := r.SessionPR("started", acmeApp.String(), 7); pr.Watch || pr.State != "merged" {
		t.Fatalf("merged row %+v", pr)
	}
}

func TestAMergedPullRequestFromAnotherBranchLeavesTheWorktree(t *testing.T) {
	checkout := pushedCheckout(t)
	d, r, _, _, _ := daemonFixture(t)
	if code, answer := workAction(t, d, map[string]any{"action": "session-create", "surface": "codex", "message": "Build", "cwd": checkout, "isolation": "worktree", "alias": "builder"}); code != http.StatusCreated {
		t.Fatal(code, answer)
	}
	ref := linkWatched(t, r, "started", 8)
	merged := openStatus(ref, "eeeeeee5555")
	merged.State, merged.HeadRef = "merged", "someone-else"
	fake := &fakeGitHub{}
	fake.setStatus(merged)
	d.github = fake
	if err := d.prs.Watch(t.Context(), time.Now()); err != nil {
		t.Fatal(err)
	}
	if work := workOf(t, r, "started"); work.State != registry.WorkActive {
		t.Fatalf("another branch's merge settled the work: %+v", work)
	}
}

func TestAReportedTasksPullRequestWakesItsSpawner(t *testing.T) {
	d, r, _, _, _ := daemonFixture(t)
	if _, err := r.CreateTask("from", "to", "Fix the login", time.Now()); err != nil {
		t.Fatal(err)
	}
	if _, err := r.SettleTask("to", registry.TaskSettlement{State: registry.TaskDone, Kind: registry.TaskKindReported, Result: "opened #42"}, time.Now()); err != nil {
		t.Fatal(err)
	}
	ref := linkWatched(t, r, "to", 42)
	fake := &fakeGitHub{}
	fake.setStatus(openStatus(ref, "aaaaaaa1111", github.Check{Name: "test", State: github.CheckFailed}))
	d.github = fake
	if err := d.prs.Watch(t.Context(), time.Now()); err != nil {
		t.Fatal(err)
	}
	if wakes := wakesFor(t, r, "to"); len(wakes) != 0 {
		t.Fatalf("a reported task was woken: %q", wakes)
	}
	if wakes := wakesFor(t, r, "from"); len(wakes) != 1 || !strings.HasPrefix(wakes[0], "[agenthail] to's pull request #42 (Fix the login): checks failed") || !strings.Contains(wakes[0], "\nhttps://github.com/acme/app/pull/42") {
		t.Fatalf("spawner wakes = %q", wakes)
	}
}

func TestAHostGitHubRefusesShowsItsProblemAndBacksOff(t *testing.T) {
	d, r, _, _, _ := daemonFixture(t)
	ref := linkWatched(t, r, "to", 42)
	fake := &fakeGitHub{watchErr: &github.UnavailableError{Reason: "gh is not signed in to github.com; run gh auth login"}}
	fake.setStatus(openStatus(ref, "aaaaaaa1111", github.Check{Name: "test", State: github.CheckFailed}))
	d.github = fake
	now := time.Now()
	if err := d.prs.Watch(t.Context(), now); err == nil {
		t.Fatal("a read without a gh sign-in reported success")
	}
	prs, _ := r.PRsForSession("to")
	if views := d.prs.Views(prs); len(views) != 1 || !strings.Contains(views[0].Problem, "gh auth login") {
		t.Fatalf("views = %+v", views)
	}
	if wakes := wakesFor(t, r, "to"); len(wakes) != 0 {
		t.Fatalf("a failed read woke: %q", wakes)
	}

	fake.watchErr = &github.RateLimitedError{Message: "API rate limit exceeded"}
	_ = d.prs.Watch(t.Context(), now)
	reads := len(fake.watchReads)
	_ = d.prs.Watch(t.Context(), now.Add(prwatch.SweepEvery))
	if len(fake.watchReads) != reads {
		t.Fatal("a rate-limited host was read again before its backoff")
	}
	fake.watchErr = nil
	if err := d.prs.Watch(t.Context(), now.Add(prwatch.BackoffFirst)); err != nil {
		t.Fatal(err)
	}
	prs, _ = r.PRsForSession("to")
	if views := d.prs.Views(prs); views[0].Problem != "" || views[0].Checks != "failing" {
		t.Fatalf("after the backoff = %+v", views)
	}
}

func TestAHostsGitHubProblemReachesASessionViewAlreadyBuilt(t *testing.T) {
	d, r, _, _, _ := daemonFixture(t)
	ref := linkWatched(t, r, "to", 42)
	fake := &fakeGitHub{}
	fake.setStatus(openStatus(ref, "aaaaaaa1111"))
	d.github = fake
	if err := d.prs.Watch(t.Context(), time.Now()); err != nil {
		t.Fatal(err)
	}
	d.discoverCatalog(t.Context())
	if prs := viewedPRs(t, d, "to"); len(prs) != 1 || prs[0].Problem != "" {
		t.Fatalf("before the refusal = %+v", prs)
	}
	fake.watchErr = &github.UnavailableError{Reason: "gh is not signed in to github.com; run gh auth login"}
	_ = d.prs.Watch(t.Context(), time.Now())
	d.discoverCatalog(t.Context())
	if prs := viewedPRs(t, d, "to"); len(prs) != 1 || !strings.Contains(prs[0].Problem, "gh auth login") {
		t.Fatalf("after the refusal = %+v", prs)
	}
}

func viewedPRs(t *testing.T, d *Daemon, id string) []prwatch.View {
	t.Helper()
	view, err := d.readSessionView(t.Context(), sessionViewRequest{Scope: "all", Limit: 50})
	if err != nil {
		t.Fatal(err)
	}
	for _, row := range view.Sessions {
		if row.ID == id {
			return row.PRs
		}
	}
	t.Fatalf("%s is not in the session view", id)
	return nil
}

func TestOfTwoSessionsHoldingOnePullRequestTheCopyChangedLaterReadsLater(t *testing.T) {
	d, reg, _, _, handler, _ := baseFixture(t)
	ref := linkWatched(t, reg, "from", 42)
	linkWatched(t, reg, "to", 42)
	fake := &fakeGitHub{viewer: "agent"}
	d.github = fake
	now := time.Now()
	read := func(head string) {
		t.Helper()
		now = now.Add(prwatch.SweepEvery)
		fake.setStatus(openStatus(ref, head))
		if err := d.prs.Watch(t.Context(), now); err != nil {
			t.Fatal(err)
		}
	}
	watch := func(session string, on bool) {
		t.Helper()
		if _, err := reg.SetPRWatch(session, acmeApp.String(), 42, on); err != nil {
			t.Fatal(err)
		}
	}
	latest := func(path string, sessions map[string][]prwatch.View) string {
		t.Helper()
		from, to := sessions["from"], sessions["to"]
		if len(from) != 1 || len(to) != 1 || from[0].LastReadAt.IsZero() || to[0].LastReadAt.IsZero() || from[0].LastReadAt.Equal(to[0].LastReadAt) {
			t.Fatalf("%s copies from=%+v to=%+v, want one read each at different times", path, from, to)
		}
		if from[0].LastReadAt.After(to[0].LastReadAt) {
			return from[0].HeadSHA
		}
		return to[0].HeadSHA
	}
	check := func(want string) {
		t.Helper()
		d.discoverCatalog(t.Context())
		viewed := map[string][]prwatch.View{"from": viewedPRs(t, d, "from"), "to": viewedPRs(t, d, "to")}
		if got := latest("session view", viewed); got != want {
			t.Errorf("the session view's latest-read copy is at %q, want %q", got, want)
		}
		response := getSnapshot(t, handler, "/api/v1/snapshot?fresh=1", "")
		var snapshot struct {
			Sessions []dashboardSession `json:"sessions"`
		}
		if err := json.Unmarshal(response.Body.Bytes(), &snapshot); err != nil {
			t.Fatal(err)
		}
		snapped := map[string][]prwatch.View{}
		for _, row := range snapshot.Sessions {
			snapped[row.ID] = row.PRs
		}
		if got := latest("snapshot", snapped); got != want {
			t.Errorf("the snapshot's latest-read copy is at %q, want %q", got, want)
		}
	}

	read("aaaaaaa1111")
	watch("to", false)
	read("bbbbbbb2222")
	check("bbbbbbb2222")
	watch("to", true)
	watch("from", false)
	read("ccccccc3333")
	check("ccccccc3333")
	before := viewedPRs(t, d, "to")
	read("ccccccc3333")
	d.discoverCatalog(t.Context())
	if after := viewedPRs(t, d, "to"); !after[0].LastReadAt.Equal(before[0].LastReadAt) {
		t.Errorf("a read that found nothing new moved lastReadAt from %v to %v", before[0].LastReadAt, after[0].LastReadAt)
	}
}

func TestOfTwoCopiesOfOnePullRequestTheWatchedOneHoldsWhatGitHubHasNow(t *testing.T) {
	d, reg, _, _, _, _ := baseFixture(t)
	ref := linkWatched(t, reg, "from", 42)
	linkWatched(t, reg, "to", 42)
	fake := &fakeGitHub{viewer: "agent"}
	d.github = fake
	now := time.Now()
	checks := func(state string) {
		fake.setStatus(openStatus(ref, "aaaaaaa1111", github.Check{Name: "test", Required: true, State: state}))
	}
	sweep := func() {
		t.Helper()
		now = now.Add(prwatch.SweepEvery)
		if err := d.prs.Watch(t.Context(), now); err != nil {
			t.Fatal(err)
		}
	}
	set := func(session, op string) {
		t.Helper()
		if code, answer := workAction(t, d, map[string]any{"action": "pr", "sessionId": session, "op": op, "pr": ref.URL()}); code != http.StatusOK {
			t.Fatalf("%s %s: %d %v", session, op, code, answer)
		}
	}
	copies := func() (from, to prwatch.View) {
		t.Helper()
		d.discoverCatalog(t.Context())
		f, o := viewedPRs(t, d, "from"), viewedPRs(t, d, "to")
		if len(f) != 1 || len(o) != 1 {
			t.Fatalf("copies from=%+v to=%+v, want one each", f, o)
		}
		return f[0], o[0]
	}
	chosen := func(from, to prwatch.View) prwatch.View {
		if from.Watch != to.Watch {
			if from.Watch {
				return from
			}
			return to
		}
		if from.LastReadAt.After(to.LastReadAt) {
			return from
		}
		return to
	}

	checks(github.CheckFailed)
	sweep()
	set("from", "unwatch")
	checks(github.CheckPending)
	sweep()
	checks(github.CheckFailed)
	set("to", "unwatch")
	set("from", "watch")
	from, to := copies()
	if !to.LastReadAt.After(from.LastReadAt) || to.Checks != "pending" {
		t.Fatalf("copies from=%+v to=%+v: the unwatched copy should be the one changed later, still pending", from, to)
	}
	if got := chosen(from, to); got.Checks != "failing" {
		t.Errorf("the copy chosen reads checks %q, want failing", got.Checks)
	}

	checks(github.CheckPassed)
	set("from", "unwatch")
	set("to", "watch")
	if got := chosen(copies()); got.Checks != "passing" {
		t.Errorf("right after a watch the copy chosen reads checks %q, want passing", got.Checks)
	}
}

func TestWatchingAPullRequestAgainAfterAPushShowsTheNewHead(t *testing.T) {
	d, reg, _, _, _, _ := baseFixture(t)
	ref := linkWatched(t, reg, "from", 42)
	fake := &fakeGitHub{viewer: "agent"}
	d.github = fake
	old := openStatus(ref, "40a2009e79fb", github.Check{Name: "test", Required: true, State: github.CheckFailed})
	old.Mergeable = "conflicting"
	fake.setStatus(old)
	if err := d.prs.Watch(t.Context(), time.Now()); err != nil {
		t.Fatal(err)
	}
	fake.setStatus(openStatus(ref, "5e0d2abb3c1d", github.Check{Name: "test", Required: true, State: github.CheckPassed}))

	watch := func() (map[string]any, prwatch.View) {
		t.Helper()
		code, answer := workAction(t, d, map[string]any{"action": "pr", "sessionId": "from", "op": "watch", "pr": ref.URL()})
		if code != http.StatusOK {
			t.Fatalf("watch: %d %v", code, answer)
		}
		encoded, _ := json.Marshal(answer["prs"])
		var views []prwatch.View
		if err := json.Unmarshal(encoded, &views); err != nil || len(views) != 1 {
			t.Fatalf("watch reply prs %s: %v", encoded, err)
		}
		return answer, views[0]
	}
	answer, view := watch()
	if view.HeadSHA != "5e0d2abb3c1d" || view.Mergeable != "mergeable" || view.Checks != "passing" {
		t.Fatalf("watch on an already watched pull request after a push answered head %s %s %s, want the new head mergeable and passing", view.HeadSHA, view.Mergeable, view.Checks)
	}
	if _, said := answer["readError"]; said {
		t.Fatalf("a read that worked reported %v", answer["readError"])
	}

	fake.mu.Lock()
	fake.watchErr = errors.New("TLS handshake timeout")
	fake.mu.Unlock()
	answer, _ = watch()
	if said, _ := answer["readError"].(string); !strings.Contains(said, "TLS handshake timeout") || !strings.Contains(said, "an earlier read") {
		t.Fatalf("watch with GitHub unreachable said readError=%q, want why and that the state shown is from an earlier read", said)
	}
}
