package daemon

import (
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/github"
)

type ciJob struct {
	name, conclusion          string
	created, started, stopped string
}

type ciAttempt struct {
	started, stopped string
	jobs             []ciJob
}

type ciRun struct {
	suite    int
	workflow string
	attempts []ciAttempt
}

func clock(t *testing.T, at string) time.Time {
	t.Helper()
	parsed, err := time.Parse(time.DateTime, "2026-12-22 "+at)
	if err != nil {
		t.Fatal(err)
	}
	return parsed
}

// ciRollup is what GitHub lists for the head at one moment, moved so that the
// moment is now. A job is listed once created, and an attempt's jobs only
// until the next attempt starts.
func ciRollup(t *testing.T, at string, required []string, runs []ciRun) []map[string]any {
	t.Helper()
	moment := clock(t, at)
	shift := time.Since(moment)
	reached := func(when string) bool { return !clock(t, when).After(moment) }
	stamp := func(when string) any {
		if !reached(when) {
			return nil
		}
		return clock(t, when).Add(shift).UTC().Format(time.RFC3339Nano)
	}
	contexts := []map[string]any{}
	for _, run := range runs {
		var now *ciAttempt
		number := 0
		for i, attempt := range run.attempts {
			if reached(attempt.started) {
				now, number = &run.attempts[i], i
			}
		}
		if now == nil {
			continue
		}
		suite := map[string]any{"databaseId": run.suite, "status": "IN_PROGRESS", "updatedAt": stamp(now.started), "app": map[string]any{"slug": "github-actions"},
			"workflowRun": map[string]any{"workflow": map[string]any{"databaseId": len(run.workflow), "name": run.workflow}}}
		if reached(now.stopped) {
			suite["status"], suite["updatedAt"] = "COMPLETED", stamp(now.stopped)
		}
		for i, job := range now.jobs {
			if !reached(job.created) {
				continue
			}
			check := map[string]any{"__typename": "CheckRun", "name": job.name, "databaseId": run.suite*1000 + number*100 + i, "checkSuite": suite,
				"isRequired": slices.Contains(required, job.name), "status": "QUEUED", "conclusion": nil, "startedAt": stamp(job.started), "completedAt": nil}
			if reached(job.started) {
				check["status"] = "IN_PROGRESS"
			}
			if reached(job.stopped) {
				check["status"], check["conclusion"], check["completedAt"] = "COMPLETED", job.conclusion, stamp(job.stopped)
			}
			contexts = append(contexts, check)
		}
	}
	return contexts
}

type replayRig struct {
	*watchRig
	reply string
}

func newReplayRig(t *testing.T) *replayRig {
	rig := &replayRig{watchRig: newWatchRig(t), reply: filepath.Join(t.TempDir(), "reply.json")}
	gh := filepath.Join(t.TempDir(), "gh")
	if err := os.WriteFile(gh, []byte("#!/bin/sh\ncat '"+rig.reply+"'\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	rig.d.github = github.GH{Path: gh}
	return rig
}

func (r *replayRig) sees(at string, required []string, runs ...ciRun) []string {
	r.t.Helper()
	rules := map[string]any{"refUpdateRule": nil, "rules": map[string]any{"nodes": []any{}}}
	if required != nil {
		rules["refUpdateRule"] = map[string]any{"requiredStatusCheckContexts": required}
	}
	contexts := ciRollup(r.t, at, required, runs)
	reply, err := json.Marshal(map[string]any{"data": map[string]any{
		"viewer": map[string]any{"login": "agent"}, "rateLimit": map[string]any{"remaining": 5000, "resetAt": time.Now().UTC()},
		"r0": map[string]any{"p42": map[string]any{
			"number": 42, "title": "Fix the login", "state": "OPEN", "mergeable": "MERGEABLE", "mergeStateStatus": "BLOCKED", "headRefOid": "aaaaaaa1111", "headRefName": "ah/x", "baseRef": rules,
			"commits": map[string]any{"nodes": []any{map[string]any{"commit": map[string]any{"statusCheckRollup": map[string]any{"contexts": map[string]any{"totalCount": len(contexts), "nodes": contexts}}}}}},
			"reviews": map[string]any{"nodes": []any{}}, "comments": map[string]any{"nodes": []any{}},
		}},
	}})
	if err != nil {
		r.t.Fatal(err)
	}
	if err := os.WriteFile(r.reply, reply, 0o644); err != nil {
		r.t.Fatal(err)
	}
	r.tick()
	return wakesFor(r.t, r.d.Registry, "to")
}

func (r *replayRig) expect(at string, notices []string, want ...string) {
	r.t.Helper()
	if len(notices) != len(want) {
		r.t.Fatalf("at %s the notices are %q, want %d", at, notices, len(want))
	}
	for i := range want {
		if !strings.Contains(notices[i], "(Fix the login): "+want[i]+".") {
			r.t.Fatalf("at %s notice %d is %q, want %q", at, i, notices[i], want[i])
		}
	}
}

var ciRequired = []string{"changes", "verify", "verify-linux", "package", "ios", "ios-release", "linux-archives"}

// A label cancelled this run while its first jobs were going and ran it again.
// The jobs that need `select` are created only once it ends.
var relabelledCI = []ciRun{
	{suite: 1, workflow: "iOS", attempts: []ciAttempt{{"20:13:47", "20:14:10", []ciJob{
		{"changes", "SUCCESS", "20:13:47", "20:13:55", "20:14:09"},
		{"ios-release", "SKIPPED", "20:14:10", "20:14:10", "20:14:10"},
		{"ios", "SKIPPED", "20:14:10", "20:14:10", "20:14:10"},
	}}}},
	{suite: 2, workflow: "CI", attempts: []ciAttempt{
		{"20:13:48", "20:14:47", []ciJob{
			{"gate", "SUCCESS", "20:13:48", "20:13:56", "20:14:07"},
			{"select", "CANCELLED", "20:13:48", "20:13:55", "20:14:19"},
			{"package", "SKIPPED", "20:14:07", "20:14:07", "20:14:07"},
			{"verify-linux", "FAILURE", "20:14:19", "20:14:38", "20:14:46"},
			{"verify", "CANCELLED", "20:14:19", "20:14:19", "20:14:19"},
			{"verify-linux-daemon", "CANCELLED", "20:14:19", "20:14:19", "20:14:19"},
			{"linux-archives", "CANCELLED", "20:14:19", "20:14:19", "20:14:19"},
		}},
		{"20:14:48", "20:24:24", []ciJob{
			{"gate", "SUCCESS", "20:14:51", "20:14:58", "20:15:08"},
			{"select", "SUCCESS", "20:14:51", "20:14:59", "20:15:23"},
			{"package", "SKIPPED", "20:15:09", "20:15:09", "20:15:09"},
			{"linux-archives", "SUCCESS", "20:15:23", "20:15:30", "20:17:38"},
			{"verify", "SUCCESS", "20:15:23", "20:15:26", "20:24:23"},
			{"verify-linux-daemon (0)", "SUCCESS", "20:15:23", "20:15:29", "20:21:09"},
			{"verify-linux", "SUCCESS", "20:22:48", "20:22:56", "20:23:02"},
		}},
	}},
}

func TestAPullRequestPassesOnlyOnceEveryRequiredCheckHasReported(t *testing.T) {
	for name, times := range map[string][]string{
		"the rerun has not created its slow jobs yet":     {"20:15:21", "20:17:21", "20:19:21", "20:21:21", "20:23:21"},
		"the first run has not created its slow jobs yet": {"20:14:15", "20:16:15", "20:18:15", "20:20:15", "20:22:15", "20:24:15"},
	} {
		t.Run(name, func(t *testing.T) {
			rig := newReplayRig(t)
			for _, at := range times {
				rig.expect(at, rig.sees(at, ciRequired, relabelledCI...))
			}
			for _, at := range []string{"20:25:21", "20:27:21"} {
				rig.expect(at, rig.sees(at, ciRequired, relabelledCI...), "all required checks passed")
			}
		})
	}
}

func TestAPullRequestWithNoRequiredChecksPassesOnlyOnceItsRunsEnd(t *testing.T) {
	run := ciRun{suite: 1, workflow: "CI", attempts: []ciAttempt{{"10:00:00", "10:10:00", []ciJob{
		{"gate", "SUCCESS", "10:00:00", "10:00:05", "10:02:00"},
		{"test", "SUCCESS", "10:02:03", "10:02:05", "10:09:59"},
	}}}}
	rig := newReplayRig(t)
	for _, at := range []string{"10:02:01", "10:04:01"} {
		rig.expect(at, rig.sees(at, nil, run))
	}
	rig.expect("10:10:01", rig.sees("10:10:01", nil, run), "all required checks passed")
}

func TestARunCancelledToRunAgainIsNotAFailure(t *testing.T) {
	for name, cancelled := range map[string]string{
		"while it is being cancelled":     "20:14:30",
		"after a job that needed another": "20:14:46",
		"before the rerun starts":         "20:14:47",
	} {
		t.Run(name, func(t *testing.T) {
			rig := newReplayRig(t)
			for _, at := range []string{cancelled, "20:16:46"} {
				rig.expect(at, rig.sees(at, ciRequired, relabelledCI...))
			}
			rig.expect("20:25:21", rig.sees("20:25:21", ciRequired, relabelledCI...), "all required checks passed")
		})
	}
}

func TestACancelledRunThatNothingReplacesIsAFailure(t *testing.T) {
	ios, ci := relabelledCI[0], relabelledCI[1]
	ci.attempts = ci.attempts[:1]
	rig := newReplayRig(t)
	rig.expect("20:14:50", rig.sees("20:14:50", ciRequired, ios, ci))
	want := "checks failed: verify-linux, verify, linux-archives; optional checks failed: select, verify-linux-daemon"
	for _, at := range []string{"20:16:50", "20:18:50"} {
		rig.expect(at, rig.sees(at, ciRequired, ios, ci), want)
	}
}

func TestARunReplacedByANewRunIsNotAFailure(t *testing.T) {
	first := ciRun{suite: 1, workflow: "CI", attempts: []ciAttempt{{"10:00:00", "10:05:10", []ciJob{
		{"lint", "FAILURE", "10:00:00", "10:00:05", "10:05:00"},
		{"shard", "CANCELLED", "10:00:00", "10:00:05", "10:05:05"},
	}}}}
	second := ciRun{suite: 2, workflow: "CI", attempts: []ciAttempt{{"10:05:11", "10:15:00", []ciJob{
		{"gate", "SUCCESS", "10:05:12", "10:05:15", "10:07:00"},
		{"lint", "SUCCESS", "10:07:01", "10:07:05", "10:12:00"},
		{"shard (0)", "SUCCESS", "10:07:01", "10:07:05", "10:15:00"},
	}}}}
	rig := newReplayRig(t)
	for _, at := range []string{"10:05:20", "10:08:00", "10:11:00"} {
		rig.expect(at, rig.sees(at, []string{"lint"}, first, second))
	}
	rig.expect("10:16:00", rig.sees("10:16:00", []string{"lint"}, first, second), "all required checks passed")
}

func TestARealFailureIsToldWhileItsRunIsStillGoing(t *testing.T) {
	run := ciRun{suite: 1, workflow: "CI", attempts: []ciAttempt{{"10:00:00", "10:20:00", []ciJob{
		{"test", "FAILURE", "10:00:00", "10:00:05", "10:03:00"},
		{"shard", "CANCELLED", "10:00:00", "10:00:05", "10:03:01"},
		{"build", "SUCCESS", "10:00:00", "10:00:05", "10:19:00"},
	}}}}
	rig := newReplayRig(t)
	rig.expect("10:03:02", rig.sees("10:03:02", []string{"test", "build"}, run), "checks failed: test")
}

func TestARerunOnTheSameHeadTellsItsOwnResultOnce(t *testing.T) {
	attempt := func(started, stopped, conclusion string) ciAttempt {
		return ciAttempt{started, stopped, []ciJob{{"test", conclusion, started, started, stopped}}}
	}
	run := ciRun{suite: 1, workflow: "CI", attempts: []ciAttempt{
		attempt("10:00:00", "10:04:00", "SUCCESS"),
		attempt("10:10:00", "10:14:00", "SUCCESS"),
		attempt("10:20:00", "10:24:00", "FAILURE"),
		attempt("10:30:00", "10:34:00", "FAILURE"),
		attempt("10:40:00", "10:44:00", "SUCCESS"),
	}}
	for name, required := range map[string][]string{"required": {"test"}, "nothing required": nil} {
		t.Run(name, func(t *testing.T) {
			rig := newReplayRig(t)
			var want []string
			for _, step := range []struct{ during, after, later, result string }{
				{"10:02:00", "10:05:00", "10:07:00", "all required checks passed"},
				{"10:12:00", "10:15:00", "10:17:00", "all required checks passed"},
				{"10:22:00", "10:25:00", "10:27:00", "checks failed: test"},
				{"10:32:00", "10:35:00", "10:37:00", "checks failed: test"},
				{"10:42:00", "10:45:00", "10:47:00", "all required checks passed"},
			} {
				rig.expect(step.during, rig.sees(step.during, required, run), want...)
				want = append(want, step.result)
				rig.expect(step.after, rig.sees(step.after, required, run), want...)
				rig.expect(step.later, rig.sees(step.later, required, run), want...)
			}
		})
	}
}

func TestACheckThatHasNotStartedShowsAsPending(t *testing.T) {
	rig := newReplayRig(t)
	rig.sees("20:15:21", ciRequired, relabelledCI...)
	if pr, _, _ := rig.d.Registry.SessionPR("to", acmeApp.String(), 42); pr.Checks != "pending" {
		t.Fatalf("the checks read %q while required checks have not started", pr.Checks)
	}
	rig.sees("20:25:21", ciRequired, relabelledCI...)
	if pr, _, _ := rig.d.Registry.SessionPR("to", acmeApp.String(), 42); pr.Checks != "passing" {
		t.Fatalf("the checks read %q once all passed", pr.Checks)
	}
}
