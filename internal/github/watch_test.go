package github

import (
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"
)

func TestGHWatchesEveryPullRequestOnAHostInOneQuery(t *testing.T) {
	queries := filepath.Join(t.TempDir(), "queries")
	open := `{"number":42,"title":"Fix","state":"OPEN","merged":false,"mergeable":"CONFLICTING","headRefOid":"abc","headRefName":"ah/x","reviewDecision":"CHANGES_REQUESTED","baseRef":{"refUpdateRule":null,"rules":{"nodes":[]}},
"commits":{"nodes":[{"commit":{"statusCheckRollup":{"contexts":{"nodes":[
{"__typename":"CheckRun","name":"test","status":"COMPLETED","conclusion":"FAILURE","isRequired":true},
{"__typename":"CheckRun","name":"lint","status":"IN_PROGRESS","conclusion":"","isRequired":false},
{"__typename":"StatusContext","context":"ci/legacy","state":"SUCCESS","isRequired":false}]}}}}]},
"reviews":{"nodes":[{"id":"R1","state":"CHANGES_REQUESTED","submittedAt":"2026-11-06T10:00:00Z","author":{"login":"pat"}},{"id":"R2","state":"PENDING","submittedAt":"2026-11-06T10:01:00Z","author":{"login":"pat"}}]},
"comments":{"nodes":[{"id":"C1","createdAt":"2026-11-06T10:02:00Z","author":null}]}}`
	merged := `{"number":7,"title":"Done","state":"CLOSED","merged":true,"mergeable":"UNKNOWN","headRefOid":"def","headRefName":"ah/y","reviewDecision":"","commits":{"nodes":[{"commit":{"statusCheckRollup":null}}]},"reviews":{"nodes":[]},"comments":{"nodes":[]}}`
	gh := stubGH(t, `printf '%s\n' "$*" >> `+queries+`
echo '{"data":{"viewer":{"login":"agent"},"rateLimit":{"remaining":4321,"resetAt":"2026-11-06T11:00:00Z"},"r0":{"p42":`+strings.ReplaceAll(open, "\n", "")+`,"p7":`+merged+`,"p9":null}}}'`)
	repo := Repo{Host: "github.com", Owner: "acme", Name: "app"}
	fix, done, gone := Ref{Repo: repo, Number: 42}, Ref{Repo: repo, Number: 7}, Ref{Repo: repo, Number: 9}

	watch, err := gh.Watch(t.Context(), "github.com", []Ref{fix, done, gone, fix}, nil)
	if err != nil {
		t.Fatal(err)
	}
	ran, _ := os.ReadFile(queries)
	if lines := strings.Count(string(ran), "\n"); lines != 1 || strings.Count(string(ran), "p42:") != 1 {
		t.Fatalf("gh ran %d times: %s", lines, ran)
	}
	if watch.Viewer != "agent" || watch.RateRemaining != 4321 || watch.RateResetAt.IsZero() {
		t.Fatalf("watch = %+v", watch)
	}
	got := watch.Statuses[fix]
	if got.State != "open" || got.Mergeable != "conflicting" || got.Review != "changes_requested" || got.HeadRef != "ah/x" {
		t.Fatalf("open status = %+v", got)
	}
	wantChecks := []Check{{"test", true, CheckFailed}, {"lint", false, CheckPending}, {"ci/legacy", false, CheckPassed}}
	if len(got.Checks) != len(wantChecks) {
		t.Fatalf("checks = %+v", got.Checks)
	}
	for i, check := range wantChecks {
		if got.Checks[i] != check {
			t.Fatalf("check %d = %+v, want %+v", i, got.Checks[i], check)
		}
	}
	if len(got.Remarks) != 2 || got.Remarks[0].Author != "pat" || got.Remarks[0].State != "changes_requested" || got.Remarks[1].Kind != RemarkComment {
		t.Fatalf("remarks = %+v, want the submitted review and the comment", got.Remarks)
	}
	if watch.Statuses[done].State != "merged" {
		t.Fatalf("merged status = %+v", watch.Statuses[done])
	}
	if _, found := watch.Statuses[gone]; found {
		t.Fatal("a pull request GitHub did not return has a status")
	}

	limited := stubGH(t, `echo "gh: API rate limit exceeded for user" >&2; exit 1`)
	var rate *RateLimitedError
	if _, err := limited.Watch(t.Context(), "github.com", []Ref{fix}, nil); !errors.As(err, &rate) {
		t.Fatalf("err = %v, want a rate limit", err)
	}
}

func TestGHReadsLatestReleasesInTheSameQueryAsPullRequests(t *testing.T) {
	queries := filepath.Join(t.TempDir(), "queries")
	merged := `{"number":7,"title":"Done","state":"CLOSED","merged":true,"mergeable":"UNKNOWN","headRefOid":"def","headRefName":"ah/y","reviewDecision":"","commits":{"nodes":[]},"reviews":{"nodes":[]},"comments":{"nodes":[]}}`
	gh := stubGH(t, `printf '%s\n' "$*" >> `+queries+`
echo '{"data":{"viewer":{"login":"agent"},"rateLimit":{"remaining":4321,"resetAt":"2026-11-06T11:00:00Z"},"r0":{"p7":`+merged+`,"latestRelease":{"tagName":"v1.2.0","url":"https://github.com/acme/app/releases/tag/v1.2.0"}},"r1":{"latestRelease":null},"r2":null}}'`)
	app, lib, gone := Repo{Host: "github.com", Owner: "acme", Name: "app"}, Repo{Host: "github.com", Owner: "acme", Name: "lib"}, Repo{Host: "github.com", Owner: "acme", Name: "gone"}
	done := Ref{Repo: app, Number: 7}

	watch, err := gh.Watch(t.Context(), "github.com", []Ref{done}, []Repo{app, lib, gone})
	if err != nil {
		t.Fatal(err)
	}
	ran, _ := os.ReadFile(queries)
	if lines := strings.Count(string(ran), "\n"); lines != 1 || strings.Count(string(ran), "latestRelease") != 3 {
		t.Fatalf("gh ran %d times: %s", lines, ran)
	}
	if watch.Statuses[done].State != "merged" {
		t.Fatalf("merged status = %+v", watch.Statuses[done])
	}
	if got := watch.Releases[app]; got.Tag != "v1.2.0" || got.URL == "" {
		t.Fatalf("app release = %+v", got)
	}
	if got, read := watch.Releases[lib]; !read || got != (Release{}) {
		t.Fatalf("lib release = %+v, read %v; want read with none published", got, read)
	}
	if _, read := watch.Releases[gone]; read {
		t.Fatal("a repository GitHub did not return has a release")
	}
}

func TestOnlyTheLatestRunOfEachCheckCounts(t *testing.T) {
	from := func(app string, workflow int, name, status, conclusion, started string, id int, required bool) string {
		at := "null"
		if started != "" {
			at = `"2026-11-23T22:34:` + started + `Z"`
		}
		suite := fmt.Sprintf(`{"status":"COMPLETED","app":{"slug":%q},"workflowRun":null}`, app)
		if workflow != 0 {
			suite = fmt.Sprintf(`{"databaseId":%d,"status":"COMPLETED","app":{"slug":%q},"workflowRun":{"workflow":{"databaseId":%d}}}`, workflow, app, workflow)
		}
		return fmt.Sprintf(`{"__typename":"CheckRun","name":%q,"status":%q,"conclusion":%q,"startedAt":%s,"databaseId":%d,"checkSuite":%s,"isRequired":%t}`, name, status, conclusion, at, id, suite, required)
	}
	run := func(name, status, conclusion, started string, id int, required bool) string {
		return from("github-actions", 7, name, status, conclusion, started, id, required)
	}
	legacy := func(name, state, created string) string {
		return fmt.Sprintf(`{"__typename":"StatusContext","context":%q,"state":%q,"createdAt":"2026-11-23T22:34:%sZ","isRequired":false}`, name, state, created)
	}
	for _, tc := range []struct {
		name     string
		contexts []string
		want     []Check
	}{
		{"a rerun that passed replaces the cancelled run", []string{
			run("ai-review status", "COMPLETED", "CANCELLED", "08", 1, false),
			run("lint", "COMPLETED", "SUCCESS", "09", 2, false),
			run("ai-review status", "COMPLETED", "SUCCESS", "37", 3, false),
		}, []Check{{"ai-review status", false, CheckPassed}, {"lint", false, CheckPassed}}},
		{"a cancelled run with no later run still fails", []string{
			run("ai-review status", "COMPLETED", "CANCELLED", "08", 1, false),
			run("lint", "COMPLETED", "SUCCESS", "09", 2, false),
		}, []Check{{"ai-review status", false, CheckFailed}, {"lint", false, CheckPassed}}},
		{"a queued rerun is pending", []string{
			run("test", "COMPLETED", "FAILURE", "08", 1, true),
			run("test", "QUEUED", "", "", 5, true),
		}, []Check{{"test", true, CheckPending}}},
		{"a later failure beats an earlier pass, whatever order GitHub lists them in", []string{
			run("test", "COMPLETED", "FAILURE", "40", 4, true),
			run("test", "COMPLETED", "SUCCESS", "10", 2, true),
		}, []Check{{"test", true, CheckFailed}}},
		{"required and optional checks are each read from their latest run", []string{
			run("test", "COMPLETED", "CANCELLED", "08", 1, true),
			run("native", "COMPLETED", "CANCELLED", "08", 2, false),
			run("test", "COMPLETED", "SUCCESS", "30", 3, true),
		}, []Check{{"test", true, CheckPassed}, {"native", false, CheckFailed}}},
		{"runs that started together are ordered by when GitHub created them", []string{
			run("test", "COMPLETED", "CANCELLED", "08", 3, true),
			run("test", "COMPLETED", "SUCCESS", "08", 9, true),
			run("test", "COMPLETED", "FAILURE", "08", 5, true),
		}, []Check{{"test", true, CheckPassed}}},
		{"checks with one name from different workflows or apps each count", []string{
			from("github-actions", 7, "build", "COMPLETED", "FAILURE", "08", 1, true),
			from("github-actions", 8, "build", "COMPLETED", "SUCCESS", "30", 2, true),
			from("buildkite", 0, "build", "COMPLETED", "SUCCESS", "40", 3, true),
		}, []Check{{"build", true, CheckFailed}, {"build", true, CheckPassed}, {"build", true, CheckPassed}}},
		{"status contexts keep their latest state", []string{
			legacy("ci/legacy", "FAILURE", "08"),
			legacy("ci/legacy", "SUCCESS", "30"),
			run("ci/legacy", "COMPLETED", "FAILURE", "09", 1, false),
		}, []Check{{"ci/legacy", false, CheckPassed}, {"ci/legacy", false, CheckFailed}}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			var node watchNode
			raw := `{"commits":{"nodes":[{"commit":{"statusCheckRollup":{"contexts":{"nodes":[` + strings.Join(tc.contexts, ",") + `]}}}}]}}`
			if err := json.Unmarshal([]byte(raw), &node); err != nil {
				t.Fatal(err)
			}
			if got := node.status(Ref{}, time.Now()).Checks; !slices.Equal(got, tc.want) {
				t.Fatalf("checks = %+v, want %+v", got, tc.want)
			}
		})
	}
}

func TestARequiredCheckThatHasNotReportedIsPending(t *testing.T) {
	const (
		classic  = `{"refUpdateRule":{"requiredStatusCheckContexts":["build","test"]},"rules":{"nodes":[]}}`
		rulesets = `{"refUpdateRule":null,"rules":{"nodes":[{"type":"DELETION","parameters":null},{"type":"REQUIRED_STATUS_CHECKS","parameters":{"requiredStatusChecks":[{"context":"build"},{"context":"test"}]}}]}}`
		none     = `{"refUpdateRule":null,"rules":{"nodes":[]}}`
		workflow = `{"refUpdateRule":null,"rules":{"nodes":[{"type":"WORKFLOWS","parameters":{}}]}}`
		denied   = `,"errors":[{"type":"FORBIDDEN","path":["r0","p42","baseRef","refUpdateRule"],"message":"Resource not accessible"}]`
	)
	build, waiting := Check{"build", true, CheckPassed}, Check{UnlistedRequired, true, CheckPending}
	for name, tc := range map[string]struct {
		state, base, merge, errors string
		total                      int
		want                       []Check
	}{
		"branch protection":                          {"OPEN", classic, "BLOCKED", "", 1, []Check{build, {"test", true, CheckPending}}},
		"a ruleset":                                  {"OPEN", rulesets, "BLOCKED", "", 1, []Check{build, {"test", true, CheckPending}}},
		"no rules":                                   {"OPEN", none, "BLOCKED", "", 1, []Check{build}},
		"a merged pull request":                      {"MERGED", classic, "UNKNOWN", "", 1, []Check{build}},
		"unreadable rules, held back by GitHub":      {"OPEN", none, "BLOCKED", denied, 1, []Check{build, waiting}},
		"unreadable rules, not worked out by GitHub": {"OPEN", none, "UNKNOWN", denied, 1, []Check{build, waiting}},
		"unreadable rules, mergeable to GitHub":      {"OPEN", none, "UNSTABLE", denied, 1, []Check{build}},
		"a deleted base branch":                      {"OPEN", "null", "UNKNOWN", "", 1, []Check{build, waiting}},
		"a required workflow, held back by GitHub":   {"OPEN", workflow, "BLOCKED", "", 1, []Check{build, waiting}},
		"more checks than one page, mergeable":       {"OPEN", classic, "CLEAN", "", 101, []Check{build}},
		"more checks than one page, held by GitHub":  {"OPEN", classic, "BLOCKED", "", 101, []Check{build, waiting}},
	} {
		t.Run(name, func(t *testing.T) {
			reply := fmt.Sprintf(`{"data":{"viewer":{"login":"agent"},"r0":{"p42":{"number":42,"state":%q,"mergeStateStatus":%q,"baseRef":%s,"commits":{"nodes":[{"commit":{"statusCheckRollup":{"contexts":{"totalCount":%d,"nodes":[{"__typename":"CheckRun","name":"build","status":"COMPLETED","conclusion":"SUCCESS","isRequired":true}]}}}}]}}}}%s}`, tc.state, tc.merge, tc.base, tc.total, tc.errors)
			ref := Ref{Repo: Repo{Host: "github.com", Owner: "acme", Name: "app"}, Number: 42}
			watch, err := stubGH(t, "echo '"+reply+"'").Watch(t.Context(), "github.com", []Ref{ref}, nil)
			if err != nil {
				t.Fatal(err)
			}
			if got := watch.Statuses[ref].Checks; !slices.Equal(got, tc.want) {
				t.Fatalf("checks = %+v, want %+v", got, tc.want)
			}
		})
	}
}
