package registry

import (
	"path/filepath"
	"slices"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
)

func TestAnUpgradedRegistryStopsWatchingTheOpenTurnsOfEndedSessions(t *testing.T) {
	path := filepath.Join(t.TempDir(), "registry.db")
	old, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	now := time.Now()
	for _, session := range []surface.Session{
		{ID: "ended-after-end", Status: surface.StatusOffline},
		{ID: "ended-mid-turn", Status: surface.StatusOffline},
		{ID: "live", Status: surface.StatusBusy},
	} {
		session.Surface, session.RuntimeKind, session.Cwd = surface.KindClaude, surface.RuntimeClaudeHost, "/work"
		if err := old.RecordObservedSession(session); err != nil {
			old.Close()
			t.Fatal(err)
		}
		if err := old.OpenTurn(session.ID, now.Add(-time.Minute)); err != nil {
			old.Close()
			t.Fatal(err)
		}
	}
	if _, err := old.EndTurn(TurnEnd{SessionID: "ended-after-end", Headline: "Opened the pull request", Source: TurnSourceTool}, "", now); err != nil {
		old.Close()
		t.Fatal(err)
	}
	if _, err := old.db.Exec(`DELETE FROM schema_migrations WHERE name='2026-11-26-your-workers-stopped-mid-turn-close-their-turn'`); err != nil {
		old.Close()
		t.Fatal(err)
	}
	if err := old.Close(); err != nil {
		t.Fatal(err)
	}
	r, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer r.Close()
	watched, err := r.WatchedSessions()
	if err != nil {
		t.Fatal(err)
	}
	if len(watched) != 1 || watched[0].ID != "live" {
		t.Fatalf("watched after upgrade: %+v", watched)
	}
	if got := currentHeadline(t, r, "ended-after-end"); got != "Opened the pull request" {
		t.Fatalf("the last end of an ended session no longer stands: %q", got)
	}
}

func stoppableSession(t *testing.T, r *Registry, id string, status surface.SessionStatus) {
	t.Helper()
	session := surface.Session{ID: id, Status: status, Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeHost, Cwd: "/work"}
	if err := r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
}

func newestTurn(t *testing.T, r *Registry, id string) int64 {
	t.Helper()
	newest, err := r.NewestTurn(id)
	if err != nil {
		t.Fatal(err)
	}
	return newest
}

func TestAStopSparesATurnOpenedOnceTheSessionResumed(t *testing.T) {
	r := coordinatorRegistry(t)
	now := time.Now()
	stoppableSession(t, r, "opened-after", surface.StatusOffline)
	stoppableSession(t, r, "reopened-after", surface.StatusOffline)
	stoppableSession(t, r, "resumed", surface.StatusIdle)
	if err := r.OpenTurn("reopened-after", now); err != nil {
		t.Fatal(err)
	}
	if err := r.OpenTurn("resumed", now.Add(-time.Second)); err != nil {
		t.Fatal(err)
	}
	seen := map[string]int64{}
	for _, id := range []string{"opened-after", "reopened-after", "resumed"} {
		seen[id] = newestTurn(t, r, id)
	}
	for _, id := range []string{"opened-after", "reopened-after"} {
		if err := r.OpenTurn(id, now); err != nil {
			t.Fatal(err)
		}
	}
	for id, newest := range seen {
		if err := r.StopOpenTurn(id, newest, now.Add(2*time.Second)); err != nil {
			t.Fatal(err)
		}
	}
	if watched := watchedIDs(t, r); len(watched) != 3 {
		t.Fatalf("a turn opened since the observer looked was stopped: %v", watched)
	}
}

func TestAStopEndsTheTurnTheObserverSawThoughItOpenedInTheMillisecondItLooked(t *testing.T) {
	r := coordinatorRegistry(t)
	now := time.Now()
	stoppableSession(t, r, "stopped", surface.StatusOffline)
	if err := r.OpenTurn("stopped", now); err != nil {
		t.Fatal(err)
	}
	watched, err := r.WatchedSessions()
	if err != nil || len(watched) != 1 {
		t.Fatalf("the open turn is not watched: %+v %v", watched, err)
	}
	if err := r.StopOpenTurn("stopped", watched[0].NewestTurn, now); err != nil {
		t.Fatal(err)
	}
	if watched := watchedIDs(t, r); slices.Contains(watched, "stopped") {
		t.Fatal("the turn a stopped session had when the observer looked is still watched")
	}
}
