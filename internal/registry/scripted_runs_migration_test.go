package registry

import (
	"path/filepath"
	"slices"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
)

func TestAnUpgradedRegistryDropsTheWaitsOfScriptedRuns(t *testing.T) {
	path := filepath.Join(t.TempDir(), "registry.db")
	old, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	sessions := []struct {
		id         string
		runtime    surface.RuntimeKind
		entrypoint string
	}{
		{"reader-run", surface.RuntimeClaudeCLI, "sdk-ts"},
		{"print-run", surface.RuntimeClaudeCLI, "sdk-cli"},
		{"started-here", surface.RuntimeClaudeCLI, "sdk-ts"},
		{"hosted", surface.RuntimeClaudeHost, "sdk-ts"},
		{"background-agent", surface.RuntimeClaudeBackground, "sdk-ts"},
		{"terminal", surface.RuntimeClaudeCLI, "cli"},
	}
	now := time.Now().UTC()
	for _, s := range sessions {
		if err := old.RecordObservedSession(surface.Session{ID: s.id, Surface: surface.KindClaude, RuntimeKind: s.runtime, Status: surface.StatusOffline, Ended: true}); err != nil {
			old.Close()
			t.Fatal(err)
		}
		if err := old.RecordTurnJudgment(TurnJudgment{SessionID: s.id, TurnID: "turn-1", EndedAt: now, JudgedAt: now, State: "waiting_person"}); err != nil {
			old.Close()
			t.Fatal(err)
		}
		if _, err := old.db.Exec(`UPDATE sessions SET entrypoint=? WHERE id=?`, s.entrypoint, s.id); err != nil {
			old.Close()
			t.Fatal(err)
		}
		if _, err := old.db.Exec(`INSERT INTO catalog_sessions(session_id,host_project,checkout,observed_at,waiting_on,usage_limit,turn_stop) VALUES(?,'null','null',?,'{"kind":"approval"}','{}','{"reason":"failed"}')`, s.id, formatTimestamp(now)); err != nil {
			old.Close()
			t.Fatal(err)
		}
		session := surface.Session{ID: s.id, Surface: surface.KindClaude, RuntimeKind: s.runtime}
		if err := old.RecordLimitStop(session, "/roots/work", surface.LimitStop{TurnID: "turn-1", RefusedAt: now, ResetsAt: now.Add(time.Hour)}); err != nil {
			old.Close()
			t.Fatal(err)
		}
	}
	if err := old.RecordSessionOrigin(OriginOf("started-here", "")); err != nil {
		old.Close()
		t.Fatal(err)
	}
	if _, err := old.db.Exec(`DELETE FROM schema_migrations WHERE name='2026-11-29-your-turns-from-scripts-never-wait'`); err != nil {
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
	if want := []string{"background-agent", "hosted", "started-here", "terminal"}; !slices.Equal(judged, want) {
		t.Fatalf("judged after upgrade: %v, want %v", judged, want)
	}
	stopped, err := queryRows(r.read, []string{}, func(row rowScanner) (string, error) {
		var id string
		return id, row.Scan(&id)
	}, `SELECT session_id FROM catalog_sessions WHERE waiting_on<>'' AND usage_limit<>'' AND turn_stop<>'' ORDER BY session_id`)
	if err != nil {
		t.Fatal(err)
	}
	if want := []string{"background-agent", "hosted", "started-here", "terminal"}; !slices.Equal(stopped, want) {
		t.Fatalf("rows still waiting, limited or stopped after upgrade: %v, want %v", stopped, want)
	}
	resumes, err := r.LimitResumes()
	if err != nil {
		t.Fatal(err)
	}
	var held []string
	for _, resume := range resumes {
		held = append(held, resume.SessionID)
	}
	slices.Sort(held)
	if want := []string{"background-agent", "hosted", "started-here", "terminal"}; !slices.Equal(held, want) {
		t.Fatalf("held for resume after upgrade: %v, want %v", held, want)
	}
}
