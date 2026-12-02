package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"slices"
	"strings"
	"sync"
	"testing"

	"github.com/zm2231/agenthail/internal/surface"
)

type resumableSurface struct {
	*daemonSurface
	mu        sync.Mutex
	running   map[string]bool
	resumes   []string
	resumeErr error
}

func (s *resumableSurface) StopRun(_ context.Context, session *surface.Session) (surface.RunStop, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	stopped := s.running[session.ID]
	delete(s.running, session.ID)
	return surface.RunStop{Stopped: stopped}, nil
}

func (s *resumableSurface) SessionAction(_ context.Context, session *surface.Session, action string) (map[string]any, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if action != "resume" {
		return nil, errors.New("unexpected lifecycle action " + action)
	}
	if s.resumeErr != nil {
		return nil, s.resumeErr
	}
	s.resumes = append(s.resumes, session.ID)
	s.running[session.ID] = true
	return map[string]any{"sessionId": session.ID, "action": action}, nil
}

func (s *resumableSurface) resumed() []string {
	s.mu.Lock()
	defer s.mu.Unlock()
	return slices.Clone(s.resumes)
}

func resumableFixture(t *testing.T, running ...string) (*Daemon, *resumableSurface, string) {
	t.Helper()
	d, r, fake, _ := projectsFixture(t)
	settleCatalog(d)
	runs := &resumableSurface{daemonSurface: fake, running: map[string]bool{}}
	for _, id := range running {
		runs.running[id] = true
	}
	d.Surfaces = []surface.Surface{runs}
	return d, runs, storedProjection(t, r, "from").Project.ID
}

func sessionAction(t *testing.T, d *Daemon, action, sessionID string) map[string]any {
	t.Helper()
	response := runDashboardAction(t, d, `{"action":"`+action+`","sessionId":"`+sessionID+`"}`)
	if response.Code != http.StatusOK {
		t.Fatalf("%s %s: %d %s", action, sessionID, response.Code, response.Body)
	}
	var answer map[string]any
	if err := json.Unmarshal(response.Body.Bytes(), &answer); err != nil {
		t.Fatal(err)
	}
	return answer
}

func TestUnarchivingASessionResumesTheRunItsArchiveStopped(t *testing.T) {
	d, runs, _ := resumableFixture(t, "from")
	for _, id := range []string{"from", "to"} {
		sessionAction(t, d, "session-archive", id)
	}
	resumed := sessionAction(t, d, "session-unarchive", "from")
	idle := sessionAction(t, d, "session-unarchive", "to")

	if got := runs.resumed(); !slices.Equal(got, []string{"from"}) {
		t.Fatalf("resumed %v, want only the session whose run the archive stopped", got)
	}
	if run, _ := resumed["run"].(map[string]any); run["resumed"] != true {
		t.Fatalf("unarchive answer: %v", resumed)
	}
	if _, found := idle["run"]; found {
		t.Fatalf("a session that wasn't running answered with a run: %v", idle)
	}
	for _, id := range []string{"from", "to"} {
		if archived, err := d.Registry.SessionArchived(id); err != nil || archived {
			t.Fatalf("%s archived=%t err=%v", id, archived, err)
		}
	}
	if got := resumeHistory(t, d, "from"); !slices.Contains(got, "session-unarchive: resumed the run its archive stopped") {
		t.Fatalf("history: %v", got)
	}
}

func TestUnarchivingAProjectResumesOnlyTheRunsItsArchiveStopped(t *testing.T) {
	d, runs, projectID := resumableFixture(t, "to")
	if response := runDashboardAction(t, d, `{"action":"project-archive","projectId":"`+projectID+`"}`); response.Code != http.StatusOK {
		t.Fatalf("project archive: %d %s", response.Code, response.Body)
	}
	response := runDashboardAction(t, d, `{"action":"project-unarchive","projectId":"`+projectID+`"}`)
	if response.Code != http.StatusOK {
		t.Fatalf("project unarchive: %d %s", response.Code, response.Body)
	}
	if got := runs.resumed(); !slices.Equal(got, []string{"to"}) {
		t.Fatalf("resumed %v, want only the session whose run the project archive stopped", got)
	}
	if !strings.Contains(response.Body.String(), `"runs":{"to":{"resumed":true}}`) {
		t.Fatalf("project unarchive answer: %s", response.Body)
	}
}

func TestAResumeThatFailsLeavesTheSessionUnarchivedAndSaysWhy(t *testing.T) {
	d, runs, _ := resumableFixture(t, "from")
	sessionAction(t, d, "session-archive", "from")
	runs.resumeErr = errors.New("the Claude host is not running")
	answer := sessionAction(t, d, "session-unarchive", "from")

	if run, _ := answer["run"].(map[string]any); run["resumed"] != false || run["error"] != "the Claude host is not running" {
		t.Fatalf("unarchive answer: %v", answer)
	}
	if archived, err := d.Registry.SessionArchived("from"); err != nil || archived {
		t.Fatalf("a failed resume undid the unarchive: archived=%t err=%v", archived, err)
	}
	if got := resumeHistory(t, d, "from"); !slices.Contains(got, "session-unarchive: the run its archive stopped was not resumed: the Claude host is not running") {
		t.Fatalf("history: %v", got)
	}
}

type stopOnlySurface struct{ *daemonSurface }

func (s stopOnlySurface) StopRun(context.Context, *surface.Session) (surface.RunStop, error) {
	return surface.RunStop{Stopped: true}, nil
}

func TestUnarchivingASessionItsSurfaceCannotResumeSucceedsWithoutARun(t *testing.T) {
	d, r, fake, _ := projectsFixture(t)
	settleCatalog(d)
	d.Surfaces = []surface.Surface{stopOnlySurface{fake}}
	if archived := sessionAction(t, d, "session-archive", "from"); !strings.Contains(fmtJSON(t, archived["run"]), `"stopped":true`) {
		t.Fatalf("archive answer: %v", archived)
	}
	answer := sessionAction(t, d, "session-unarchive", "from")
	if _, found := answer["run"]; found {
		t.Fatalf("a run its surface can't resume answered as a failed resume: %v", answer)
	}
	if archived, err := r.SessionArchived("from"); err != nil || archived {
		t.Fatalf("archived=%t err=%v", archived, err)
	}
	if got := resumeHistory(t, d, "from"); len(got) != 0 {
		t.Fatalf("history: %v", got)
	}
}

type goalPausingSurface struct {
	*daemonSurface
	mu      sync.Mutex
	paused  map[string]bool
	updates []string
}

func (s *goalPausingSurface) StopRun(_ context.Context, session *surface.Session) (surface.RunStop, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	return surface.RunStop{GoalPaused: s.paused[session.ID]}, nil
}

func (s *goalPausingSurface) UpdateGoal(_ context.Context, session *surface.Session, update surface.GoalUpdate) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.updates = append(s.updates, session.ID+"="+*update.Status)
	return nil
}

func TestUnarchivingASessionMakesTheGoalItsArchivePausedActiveAgain(t *testing.T) {
	d, _, fake, _ := projectsFixture(t)
	settleCatalog(d)
	goals := &goalPausingSurface{daemonSurface: fake, paused: map[string]bool{"from": true}}
	d.Surfaces = []surface.Surface{goals}
	for _, id := range []string{"from", "to"} {
		archived := sessionAction(t, d, "session-archive", id)
		if want := id == "from"; strings.Contains(fmtJSON(t, archived["run"]), `"goalPaused":true`) != want {
			t.Fatalf("archive %s answer: %v", id, archived)
		}
	}
	resumed := sessionAction(t, d, "session-unarchive", "from")
	sessionAction(t, d, "session-unarchive", "to")

	if !slices.Equal(goals.updates, []string{"from=active"}) {
		t.Fatalf("goal updates %v, want only the goal the archive paused made active", goals.updates)
	}
	if run, _ := resumed["run"].(map[string]any); run["resumed"] != true {
		t.Fatalf("unarchive answer: %v", resumed)
	}
}

func fmtJSON(t *testing.T, value any) string {
	t.Helper()
	data, err := json.Marshal(value)
	if err != nil {
		t.Fatal(err)
	}
	return string(data)
}

func resumeHistory(t *testing.T, d *Daemon, sessionID string) []string {
	t.Helper()
	entries, err := d.Registry.ListHistory(100, sessionID)
	if err != nil {
		t.Fatal(err)
	}
	var results []string
	for _, entry := range entries {
		if entry.Kind == "session-operation" && strings.HasPrefix(entry.Result, "session-unarchive") {
			results = append(results, entry.Result)
		}
	}
	return results
}
