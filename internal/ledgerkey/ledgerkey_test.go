package ledgerkey

import (
	"encoding/json"
	"errors"
	"path/filepath"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/projectresolve"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func TestAProjectsLedgerFollowsEachChangeToWhatNamesIt(t *testing.T) {
	r, err := registry.Open(filepath.Join(t.TempDir(), "registry.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { r.Close() })
	store := ledger.NewStore(r.WriteDB(), r.ReadDB())
	record := func(t *testing.T, session, folder, key string) {
		t.Helper()
		project, err := json.Marshal(projectresolve.CatalogProject{ID: key, LocalID: "implicit:" + folder, DisplayName: "Widget", RootPath: folder, Kind: projectresolve.CatalogProjectGit, Key: key})
		if err != nil {
			t.Fatal(err)
		}
		state := registry.CatalogSessionState{
			Session: surface.Session{ID: session, Name: session, Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Cwd: folder, Status: surface.StatusIdle, LastActive: time.Now()},
			Project: project, Checkout: json.RawMessage(`{}`), ObservedAt: time.Now(), ProjectionFingerprint: session + key,
		}
		if _, _, err := r.RecordCatalogSession(state, registry.CatalogEvent{Type: "session.upserted", EntityID: session, Payload: json.RawMessage(`{}`)}); err != nil {
			t.Fatal(err)
		}
	}
	reads := func(t *testing.T, id, want string) {
		t.Helper()
		key, err := Resolve(r, store, "h-here", id)
		var refusal *Refusal
		if errors.As(err, &refusal) && refusal.Code == CodeUnknown {
			err = nil
		}
		if err != nil || key != want {
			t.Fatalf("the ledger of %s = %q, %v; want %q", id, key, err, want)
		}
	}

	t.Run("a session's project", func(t *testing.T) {
		reads(t, "implicit:/work/widget", "")
		record(t, "s-widget", "/work/widget", "repo:github.com/acme/widget")
		reads(t, "implicit:/work/widget", "repo:github.com/acme/widget")
		record(t, "s-widget", "/work/widget", "repo:github.com/acme/renamed")
		reads(t, "implicit:/work/widget", "repo:github.com/acme/renamed")
		if _, err := r.WriteDB().Exec(`DELETE FROM catalog_sessions WHERE session_id='s-widget'`); err != nil {
			t.Fatal(err)
		}
		reads(t, "implicit:/work/widget", "")
	})
	t.Run("the host a session runs on", func(t *testing.T) {
		record(t, "s-here", "/work/moved", "repo:github.com/acme/here")
		record(t, "s-there", "/work/moved", "repo:github.com/acme/there")
		if _, err := r.WriteDB().Exec(`UPDATE sessions SET host_id='h-other' WHERE id='s-there'`); err != nil {
			t.Fatal(err)
		}
		reads(t, "implicit:/work/moved", "repo:github.com/acme/here")
		if _, err := r.WriteDB().Exec(`UPDATE sessions SET host_id=CASE id WHEN 's-there' THEN '' ELSE 'h-other' END WHERE id IN ('s-here','s-there')`); err != nil {
			t.Fatal(err)
		}
		reads(t, "implicit:/work/moved", "repo:github.com/acme/there")
	})
	t.Run("an added project", func(t *testing.T) {
		reads(t, "p-notes", "")
		if _, err := r.AddProject(registry.ProjectRecord{ID: "p-notes", WorkspaceRoot: t.TempDir(), Title: "Notes"}, ""); err != nil {
			t.Fatal(err)
		}
		reads(t, "p-notes", registry.LedgerProjectKey("p-notes"))
		if _, err := r.SetProjectRepository("p-notes", "repo:github.com/acme/notes", nil); err != nil {
			t.Fatal(err)
		}
		reads(t, "p-notes", "repo:github.com/acme/notes")
	})
	t.Run("a link", func(t *testing.T) {
		record(t, "s-fork", "/work/fork", "repo:github.com/acme/fork")
		reads(t, "implicit:/work/fork", "repo:github.com/acme/fork")
		for _, linked := range []bool{true, false} {
			if _, err := r.SetProjectLink("repo:github.com/acme/fork", "repo:github.com/acme/upstream", linked); err != nil {
				t.Fatal(err)
			}
			want := "repo:github.com/acme/fork"
			if linked {
				want = "repo:github.com/acme/upstream"
			}
			reads(t, "implicit:/work/fork", want)
		}
	})
	t.Run("a lead", func(t *testing.T) {
		record(t, "s-lead", "/work/other", "repo:github.com/acme/other")
		reads(t, "implicit:/work/led", "")
		spec := registry.CoordinatorSpec{ProjectID: "repo:github.com/acme/led", ProjectRoot: "/work/led", Name: "led-lead", Surface: "claude", Cwd: "/work/led"}
		if _, err := r.SetCoordinator(spec, registry.CoordinatorChange{SessionID: "s-lead", ChangedBy: "fixture"}); err != nil {
			t.Fatal(err)
		}
		reads(t, "implicit:/work/led", "repo:github.com/acme/led")
	})
}
