package registry

import (
	"path/filepath"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
)

func TestAnUpgradedRegistryHoldsACanceledStopUntilItsReset(t *testing.T) {
	path := filepath.Join(t.TempDir(), "registry.db")
	old, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	session := surface.Session{ID: "limited", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI}
	resets := time.Now().Add(time.Hour).Truncate(time.Millisecond)
	for _, step := range []func() error{
		func() error { return old.RecordObservedSession(session) },
		func() error {
			return old.RecordLimitStop(session, "/roots/work", surface.LimitStop{TurnID: "u1", RefusedAt: time.Now(), ResetsAt: resets})
		},
		func() error { _, err := old.QueueMessageWithKey(session.ID, "next step", ""); return err },
		func() error { _, err := old.db.Exec(`UPDATE limit_resumes SET state='canceled'`); return err },
		func() error {
			_, err := old.db.Exec(`INSERT INTO project_settings(project_id,name,value,changed_at_ms,origin_host) VALUES('p','limit-resume','off',1,'')`)
			return err
		},
		func() error {
			_, err := old.db.Exec(`DELETE FROM schema_migrations WHERE name='2026-12-03-usage-limit-stops-wait-for-their-reset'`)
			return err
		},
	} {
		if err := step(); err != nil {
			old.Close()
			t.Fatal(err)
		}
	}
	old.Close()

	r, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer r.Close()
	if stop, _, err := r.LimitResumeFor(session.ID); err != nil || stop.State != LimitResumeWaiting {
		t.Fatalf("stop=%+v err=%v", stop, err)
	}
	if claimed, err := r.ClaimNextMessage(session.ID, resets.Add(-time.Minute)); err != nil || claimed != nil {
		t.Fatalf("the upgraded stop let a message go before its reset: %+v err=%v", claimed, err)
	}
	var settings int
	if err := r.db.QueryRow(`SELECT COUNT(*) FROM project_settings WHERE name='limit-resume'`).Scan(&settings); err != nil || settings != 0 {
		t.Fatalf("limit-resume settings=%d err=%v", settings, err)
	}
}
