package registry

import (
	"path/filepath"
	"slices"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
)

func TestAnUpgradedRegistryDropsTheWaitsOfScriptRunsResumedInTheHost(t *testing.T) {
	path := filepath.Join(t.TempDir(), "registry.db")
	old, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	sessions := []surface.Session{
		{ID: "resumed-reader", RuntimeKind: surface.RuntimeClaudeHost, Entrypoint: "sdk-ts"},
		{ID: "started-in-the-host", RuntimeKind: surface.RuntimeClaudeHost, Entrypoint: "sdk-ts", Source: "agenthail"},
		{ID: "started-by-an-agent", RuntimeKind: surface.RuntimeClaudeHost, Entrypoint: "sdk-ts"},
		{ID: "resumed-terminal", RuntimeKind: surface.RuntimeClaudeHost, Entrypoint: "cli"},
	}
	now := time.Now().UTC()
	for _, s := range sessions {
		s.Surface, s.Status, s.Ended = surface.KindClaude, surface.StatusOffline, true
		if err := old.RecordObservedSession(s); err != nil {
			old.Close()
			t.Fatal(err)
		}
		if err := old.RecordTurnJudgment(TurnJudgment{SessionID: s.ID, TurnID: "turn-1", EndedAt: now, JudgedAt: now, State: "waiting_person"}); err != nil {
			old.Close()
			t.Fatal(err)
		}
		if err := old.RecordLimitStop(s, "/roots/work", surface.LimitStop{TurnID: "turn-1", RefusedAt: now, ResetsAt: now.Add(time.Hour)}); err != nil {
			old.Close()
			t.Fatal(err)
		}
		if _, err := old.db.Exec(`INSERT INTO catalog_sessions(session_id,host_project,checkout,observed_at,waiting_on) VALUES(?,'null','null',?,'{"kind":"approval"}')`, s.ID, formatTimestamp(now)); err != nil {
			old.Close()
			t.Fatal(err)
		}
	}
	if err := old.RecordSessionOrigin(OriginOf("started-by-an-agent", "lead")); err != nil {
		old.Close()
		t.Fatal(err)
	}
	if _, err := old.db.Exec(`DELETE FROM schema_migrations WHERE name='2026-12-04-script-runs-resumed-in-the-host-never-wait'`); err != nil {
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
	judgments, err := r.TurnJudgments("", 100)
	if err != nil {
		t.Fatal(err)
	}
	var judged []string
	for _, j := range judgments {
		judged = append(judged, j.SessionID)
	}
	slices.Sort(judged)
	kept := []string{"resumed-terminal", "started-by-an-agent", "started-in-the-host"}
	if !slices.Equal(judged, kept) {
		t.Fatalf("judged after upgrade: %v, want %v", judged, kept)
	}
	waiting, err := queryRows(r.read, []string{}, func(row rowScanner) (string, error) {
		var id string
		return id, row.Scan(&id)
	}, `SELECT session_id FROM catalog_sessions WHERE waiting_on<>'' ORDER BY session_id`)
	if err != nil {
		t.Fatal(err)
	}
	if !slices.Equal(waiting, kept) {
		t.Fatalf("rows still waiting after upgrade: %v, want %v", waiting, kept)
	}
	resuming, err := queryRows(r.read, []string{}, func(row rowScanner) (string, error) {
		var id string
		return id, row.Scan(&id)
	}, `SELECT session_id FROM limit_resumes ORDER BY session_id`)
	if err != nil {
		t.Fatal(err)
	}
	if !slices.Equal(resuming, kept) {
		t.Fatalf("limit resumes after upgrade: %v, want %v", resuming, kept)
	}
}
