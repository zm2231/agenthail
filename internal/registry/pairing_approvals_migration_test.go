package registry

import (
	"encoding/json"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
)

func TestAnApprovalAskedBeforeAnUpgradeSurvivesItAndPairingsCanBeAskedAfter(t *testing.T) {
	path := filepath.Join(t.TempDir(), "registry.db")
	old, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	now := time.Now()
	ask := func(r *Registry, api, body string) (Ask, error) {
		raised, _, err := r.RaiseApproval(Ask{Title: "t", Questions: []AskQuestion{{Question: "q", Options: []AskOption{{ID: ApprovalAllow, Label: "Allow once"}}}}},
			Approval{SessionID: "worker", API: api, Payload: json.RawMessage(body), Description: "d", ExpiresAt: now.Add(time.Hour)}, now)
		return raised, err
	}
	steps := []string{
		`DELETE FROM schema_migrations WHERE name='2026-12-02-your-pairings-ask-you-first'`,
		`ALTER TABLE approvals RENAME TO approvals_new`,
		strings.Replace(approvalsTable(t, old), "'settings','pairing'", "'settings'", 1),
		`INSERT INTO approvals SELECT * FROM approvals_new`,
		`DROP TABLE approvals_new`,
		`CREATE INDEX IF NOT EXISTS approvals_payload ON approvals(session_id, payload_sha256)`,
	}
	if err := old.RecordObservedSession(surface.Session{ID: "worker", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Status: surface.StatusIdle}); err != nil {
		old.Close()
		t.Fatal(err)
	}
	for _, step := range steps {
		if _, err := old.db.Exec(step); err != nil {
			old.Close()
			t.Fatalf("%s: %v", step, err)
		}
	}
	before, err := ask(old, "action", `{"action":"channel-create","channel":"kept"}`)
	if err != nil {
		old.Close()
		t.Fatal(err)
	}
	if _, err := ask(old, "pairing", `{}`); err == nil {
		old.Close()
		t.Fatal("the old table took a pairing approval; the test is not on the old schema")
	}
	if err := old.Close(); err != nil {
		t.Fatal(err)
	}

	r, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer r.Close()
	if kept, found, err := r.Approval(before.ID); err != nil || !found || string(kept.Payload) != `{"action":"channel-create","channel":"kept"}` {
		t.Fatalf("approval asked before the upgrade = %+v found=%v err=%v", kept, found, err)
	}
	if _, err := ask(r, "pairing", `{"method":"POST","path":"/api/v1/pairings"}`); err != nil {
		t.Fatalf("a pairing approval after the upgrade: %v", err)
	}
}

func approvalsTable(t *testing.T, r *Registry) string {
	t.Helper()
	var definition string
	if err := r.db.QueryRow(`SELECT sql FROM sqlite_master WHERE type='table' AND name='approvals'`).Scan(&definition); err != nil {
		t.Fatal(err)
	}
	return definition
}
