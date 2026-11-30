package daemon

import (
	"context"
	"encoding/json"
	"net/http"
	"path/filepath"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/testkit"
)

func TestEveryPairedHostSeesAnotherHostsArchivedSessionsWorktreeRemoved(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	ctx := context.Background()
	source := newFederationNode(t, "worker", "other")
	now := time.Now()
	source.fake.mu.Lock()
	worker := source.fake.sessions["worker"]
	worker.Status, worker.Ended, worker.LastActive = surface.StatusNotLoaded, true, now.Add(-72*time.Hour)
	source.fake.sessions["worker"] = worker
	source.fake.mu.Unlock()
	if err := source.reg.RecordObservedSession(worker); err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(t.TempDir(), "wt")
	if err := source.reg.BeginWork(registry.WorkRecord{WorktreePath: path, RepoRoot: filepath.Dir(path), Branch: "ah/worker", BaseRef: "main", BaseCommit: "base"}, now); err != nil {
		t.Fatal(err)
	}
	if activated, err := source.reg.ActivateWork(path, "worker"); err != nil || !activated {
		t.Fatalf("activate %t %v", activated, err)
	}
	if settled, err := source.reg.SettleWork("worker", registry.WorkSettledMerged, now); err != nil || !settled {
		t.Fatalf("settle %t %v", settled, err)
	}
	if err := source.reg.SetWorkCleanup(path, registry.WorkCleanupKept, registry.WorkKeptOpen, nil); err != nil {
		t.Fatal(err)
	}
	if err := source.reg.ArchiveSession("worker", now); err != nil {
		t.Fatal(err)
	}
	source.daemon.discoverCatalog(ctx)
	source.fake.mu.Lock()
	delete(source.fake.sessions, "worker")
	source.fake.mu.Unlock()
	for range catalogOmissionThreshold + 1 {
		source.daemon.discoverCatalog(ctx)
	}
	if listing, err := source.reg.CatalogListingForEntities([]string{"worker"}); err != nil || !listing.Retired["worker"] {
		t.Fatalf("the archived session that left the listing did not retire: %+v %v", listing.Retired, err)
	}
	source.serve(t, nil)

	peers := map[string]*federationNode{}
	hostIDs := map[string]string{}
	for _, name := range []string{"peer-a", "peer-b"} {
		peer := newFederationNode(t, name+"-own")
		peer.start(t, testRoots(source.server))
		hostIDs[name] = peer.pair(t, source, "source").ID
		peers[name] = peer
	}
	cleanup := func(peer *federationNode, hostID, filter string) string {
		response := peer.request(t, http.MethodGet, "/api/v1/snapshot?fresh=1&scope=archived"+filter, nil)
		if response.Code != http.StatusOK {
			t.Fatalf("snapshot status=%d body=%s", response.Code, response.Body.String())
		}
		var state dashboardState
		if err := json.Unmarshal(response.Body.Bytes(), &state); err != nil {
			t.Fatal(err)
		}
		for _, row := range state.Sessions {
			if row.ID == hosts.Qualify(hostID, "worker") {
				if row.Worktree == nil {
					return "none"
				}
				return row.Worktree.Cleanup
			}
		}
		return "unlisted"
	}
	for name, peer := range peers {
		testkit.Eventually(t, name+" mirrors the kept worktree", 10*time.Second, func() bool {
			return cleanup(peer, hostIDs[name], "&worktree=settled") == registry.WorkCleanupKept
		})
	}

	record, found, err := source.reg.WorkForSession("worker")
	if err != nil || !found {
		t.Fatalf("work %v %v", found, err)
	}
	if _, err := source.daemon.setWorkCleanup(record, registry.WorkCleanupRemoved, "", nil); err != nil {
		t.Fatal(err)
	}
	source.daemon.discoverCatalog(ctx)
	for name, peer := range peers {
		testkit.Eventually(t, name+" drops the removed worktree", 10*time.Second, func() bool {
			return cleanup(peer, hostIDs[name], "&worktree=settled") == "unlisted" && cleanup(peer, hostIDs[name], "") == registry.WorkCleanupRemoved
		})
	}
}
