package daemon

import (
	"context"
	"errors"
	"net/http"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/github"
	"github.com/zm2231/agenthail/internal/testkit"
)

func TestAHostWithoutAGitHubSignInReadsPullRequestsThroughAPairedHost(t *testing.T) {
	forge, mac, record := widgetOnTwoHosts(t)
	signedOut := &github.UnavailableError{Reason: "gh is not signed in to github.com; run gh auth login"}
	forge.daemon.localGitHub = &fakeGitHub{err: signedOut, watchErr: signedOut}
	macGitHub := &fakeGitHub{
		prs:      map[github.Ref]github.PullRequest{{Repo: acmeApp, Number: 42}: acmePR(42, "Fix the login")},
		branches: map[github.Branch][]github.PullRequest{{Repo: acmeApp, Head: "fix-login"}: {acmePR(42, "Fix the login")}},
		viewer:   "person",
	}
	macGitHub.setStatus(github.Status{Ref: github.Ref{Repo: acmeApp, Number: 42}, Title: "Fix the login", State: "open", HeadSHA: "abc123", Checks: []github.Check{{Name: "test", State: github.CheckPassed}}})
	mac.daemon.localGitHub = macGitHub

	response := forge.request(t, http.MethodPost, "/api/v1/actions", map[string]any{"action": "pr", "sessionId": "local-a", "op": "link", "pr": "https://github.com/acme/app/pull/42"})
	if response.Code != http.StatusOK {
		t.Fatalf("link status=%d body=%s", response.Code, response.Body)
	}
	if pr, found, err := forge.reg.SessionPR("local-a", "github.com/acme/app", 42); err != nil || !found || pr.Title != "Fix the login" || pr.HeadSHA != "abc123" {
		t.Fatalf("linked row = %+v, %v, %v", pr, found, err)
	}
	response = forge.request(t, http.MethodPost, "/api/v1/actions", map[string]any{"action": "pr", "sessionId": "local-a", "op": "link", "pr": "https://github.com/acme/app/pull/43"})
	if response.Code != http.StatusNotFound || !strings.Contains(response.Body.String(), "not_found") {
		t.Fatalf("a pull request the paired host can't find: status=%d body=%s", response.Code, response.Body)
	}

	ctx := context.Background()
	ref := github.Ref{Repo: acmeApp, Number: 42}
	watch, err := forge.daemon.github.Watch(ctx, "github.com", []github.Ref{ref}, nil)
	if err != nil || watch.Viewer != "person" || watch.Statuses[ref].Checks[0].State != github.CheckPassed {
		t.Fatalf("watch = %+v, %v", watch, err)
	}
	branch := github.Branch{Repo: acmeApp, Head: "fix-login"}
	found, err := forge.daemon.github.BranchPullRequests(ctx, []github.Branch{branch, {Repo: acmeApp, Head: "other"}})
	if err != nil || len(found) != 1 || found[branch][0].Number != 42 {
		t.Fatalf("branch pull requests = %+v, %v", found, err)
	}

	macGitHub.err = &github.RateLimitedError{Message: "GitHub rate limit on github.com"}
	var limited *github.RateLimitedError
	if _, err := forge.daemon.github.PullRequest(ctx, ref); !errors.As(err, &limited) || !strings.Contains(err.Error(), record.Name) {
		t.Fatalf("a rate limit on the paired host: %v", err)
	}

	macGitHub.err = nil
	mac.gate.noGitHubReads.Store(true)
	if _, err := forge.daemon.github.PullRequest(ctx, ref); !strings.Contains(err.Error(), record.Name+": its Agenthail is too old") {
		t.Fatalf("a paired host from before GitHub reads: %v", err)
	}
	mac.gate.noGitHubReads.Store(false)

	macGitHub.err = &github.UnavailableError{Reason: "gh is not installed"}
	_, err = forge.daemon.github.PullRequest(ctx, ref)
	var unavailable *github.UnavailableError
	if !errors.As(err, &unavailable) || !strings.Contains(err.Error(), "not signed in") || !strings.Contains(err.Error(), record.Name+": gh is not installed") {
		t.Fatalf("with no host signed in: %v", err)
	}

	mac.stop()
	testkit.Eventually(t, "the paired host seen as down", 10*time.Second, func() bool {
		host, _ := forge.daemon.pairedHost(record.ID)
		state, _ := host.status()
		return state != hostStateConnected
	})
	response = forge.request(t, http.MethodPost, "/api/v1/actions", map[string]any{"action": "pr", "sessionId": "local-a", "op": "link", "pr": "https://github.com/acme/app/pull/42"})
	if response.Code != http.StatusConflict || !strings.Contains(response.Body.String(), record.Name+": not connected") {
		t.Fatalf("with the paired host down: status=%d body=%s", response.Code, response.Body)
	}
}
