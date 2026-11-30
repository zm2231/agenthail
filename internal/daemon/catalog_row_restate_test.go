package daemon

import (
	"context"
	"encoding/json"
	"path/filepath"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func TestARetiredArchivedSessionsWorktreePinAndNameReachTheStream(t *testing.T) {
	d, reg, fake, _, _ := daemonFixture(t)
	ctx := context.Background()
	now := time.Now()
	old := surface.Session{ID: "old", Name: "old", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusIdle, LastActive: now.Add(-96 * time.Hour)}
	fake.sessions[old.ID] = old
	if err := reg.RecordObservedSession(old); err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(t.TempDir(), "wt")
	if err := reg.BeginWork(registry.WorkRecord{WorktreePath: path, RepoRoot: filepath.Dir(path), Branch: "ah/old", BaseRef: "main", BaseCommit: "base"}, now); err != nil {
		t.Fatal(err)
	}
	if activated, err := reg.ActivateWork(path, "old"); err != nil || !activated {
		t.Fatalf("activate %t %v", activated, err)
	}
	if settled, err := reg.SettleWork("old", registry.WorkSettledTaskReported, now); err != nil || !settled {
		t.Fatalf("settle %t %v", settled, err)
	}
	if err := reg.SetWorkCleanup(path, registry.WorkCleanupKept, "it holds ignored files", []string{".env"}); err != nil {
		t.Fatal(err)
	}
	if err := reg.ArchiveSession("old", now); err != nil {
		t.Fatal(err)
	}
	d.discoverCatalog(ctx)
	delete(fake.sessions, old.ID)
	for range catalogOmissionThreshold + 1 {
		d.discoverCatalog(ctx)
	}
	if listing, err := reg.CatalogListingForEntities([]string{"old"}); err != nil || !listing.Retired["old"] {
		t.Fatalf("the archived session that left the listing did not retire: %+v %v", listing.Retired, err)
	}
	_, retired, err := reg.CatalogState()
	if err != nil {
		t.Fatal(err)
	}
	if err := reg.ArchiveSession("old", now.Add(time.Minute)); err != nil {
		t.Fatal(err)
	}
	d.discoverCatalog(ctx)
	if queued, err := reg.CatalogRowChanges(10); err != nil || len(queued) != 0 {
		t.Fatalf("archiving the session again left it queued: %+v %v", queued, err)
	}
	if _, after, err := reg.CatalogState(); err != nil || after != retired {
		t.Fatalf("archiving the session again sent events: %d -> %d %v", retired, after, err)
	}

	streamed := func(step string, change func(), shows func(dashboardSession) bool) {
		t.Helper()
		_, before, err := reg.CatalogState()
		if err != nil {
			t.Fatal(err)
		}
		change()
		d.discoverCatalog(ctx)
		window, err := reg.CatalogEventsAfter(before, 50)
		if err != nil {
			t.Fatal(err)
		}
		for _, event := range window.Events {
			var payload struct {
				Session dashboardSession `json:"session"`
			}
			if event.Type == "session.upserted" && json.Unmarshal(event.Payload, &payload) == nil && payload.Session.ID == "old" && shows(payload.Session) {
				return
			}
		}
		t.Fatalf("%s sent no event carrying it: %d events", step, len(window.Events))
	}
	streamed("removing the worktree", func() {
		record := workOf(t, reg, "old")
		if _, err := d.setWorkCleanup(record, registry.WorkCleanupRemoved, "", nil); err != nil {
			t.Fatal(err)
		}
	}, func(row dashboardSession) bool {
		return row.Archived && row.Worktree != nil && row.Worktree.Cleanup == registry.WorkCleanupRemoved
	})
	streamed("naming the session", func() {
		if err := reg.SetAlias("renamed", "old"); err != nil {
			t.Fatal(err)
		}
	}, func(row dashboardSession) bool { return row.Alias == "renamed" })
	_, settled, err := reg.CatalogState()
	if err != nil {
		t.Fatal(err)
	}
	d.discoverCatalog(ctx)
	if _, after, err := reg.CatalogState(); err != nil || after != settled {
		t.Fatalf("a pass with nothing changed sent events: %d -> %d %v", settled, after, err)
	}
	if queued, err := reg.CatalogRowChanges(10); err != nil || len(queued) != 0 {
		t.Fatalf("restated rows are still queued: %+v %v", queued, err)
	}
	streamed("pinning the session", func() {
		if _, err := d.doSessionPin(true, "old"); err != nil {
			t.Fatal(err)
		}
	}, func(row dashboardSession) bool { return !row.PinnedAt.IsZero() })
}
