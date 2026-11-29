package registry

import (
	"path/filepath"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
)

func TestARegistryFromBeforeProjectArchivesUpgradesAndRemembersAStoppedRun(t *testing.T) {
	path := filepath.Join(t.TempDir(), "registry.db")
	old, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	for _, id := range []string{"kept", "member"} {
		if err := old.RecordObservedSession(surface.Session{ID: id, Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop}); err != nil {
			t.Fatal(err)
		}
	}
	if err := old.ArchiveSession("kept", time.Now()); err != nil {
		t.Fatal(err)
	}
	asBeforePresentationTriggers(t, old)
	for _, statement := range []string{`ALTER TABLE session_archive DROP COLUMN project_id`, `ALTER TABLE session_archive DROP COLUMN stopped_run`, `DELETE FROM schema_migrations WHERE name IN ('2026-11-29-project-archives-hold-their-sessions','2026-11-29-work-stopped-by-an-archive-resumes-on-unarchive')`} {
		if _, err := old.db.Exec(statement); err != nil {
			old.Close()
			t.Fatal(err)
		}
	}
	if err := old.Close(); err != nil {
		t.Fatal(err)
	}

	r, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer r.Close()
	project := ProjectRecord{ID: "p", WorkspaceRoot: "/src/p"}
	if err := r.ArchiveStoppedSession("member", project.ID, true, time.Now()); err != nil {
		t.Fatal(err)
	}
	if err := r.ArchiveProject(project, time.Now()); err != nil {
		t.Fatal(err)
	}
	if state, err := r.ArchiveState(); err != nil || state.ByProject["member"] != "p" || state.ByProject["kept"] != "" || len(state.Sessions) != 2 {
		t.Fatalf("archive after the upgrade: %+v err=%v", state, err)
	}
	if stopped, err := r.UnarchiveProject(project.ID); err != nil || len(stopped) != 1 || stopped[0] != "member" {
		t.Fatalf("sessions whose run the project archive stopped: %v err=%v", stopped, err)
	}
	if stopped, err := r.UnarchiveSession("kept"); err != nil || stopped {
		t.Fatalf("a session archived without stopping a run: stopped=%t err=%v", stopped, err)
	}
	if state, err := r.ArchiveState(); err != nil || len(state.Sessions) != 0 {
		t.Fatalf("unarchive after the upgrade: %+v err=%v", state, err)
	}
}
