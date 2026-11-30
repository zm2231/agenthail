package daemon

import (
	"bufio"
	"context"
	"fmt"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/testkit"
)

// forkingSurface forks into a session its listing then holds, without
// writing anything the catalog watches, as Codex does when a fork lands in a
// dated rollout folder.
type forkingSurface struct{ *watchingSurface }

func (f *forkingSurface) ForkSession(_ context.Context, source *surface.Session, _ surface.ForkOptions) (*surface.Session, error) {
	fork := surface.Session{ID: source.ID + "-fork", Surface: f.kind, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusIdle, Cwd: source.Cwd, LastActive: time.Now().UTC()}
	f.mu.Lock()
	f.added = append(f.added, fork)
	f.mu.Unlock()
	return &fork, nil
}

func catalogUpserts(t *testing.T, d *Daemon) <-chan string {
	t.Helper()
	server := httptest.NewServer(dashboardRouter(d))
	t.Cleanup(server.Close)
	ctx, cancel := context.WithCancel(context.Background())
	t.Cleanup(cancel)
	window, follower, err := d.catalog.subscribe(0)
	if err != nil {
		t.Fatal(err)
	}
	follower.Cancel()
	request, err := http.NewRequestWithContext(ctx, http.MethodGet, server.URL+"/api/v1/catalog-events?after="+fmt.Sprint(window.LatestSeq), nil)
	if err != nil {
		t.Fatal(err)
	}
	request.Header.Set("Authorization", "Bearer secret")
	response, err := http.DefaultClient.Do(request)
	if err != nil {
		t.Fatal(err)
	}
	if response.StatusCode != http.StatusOK {
		response.Body.Close()
		t.Fatalf("catalog stream status=%d", response.StatusCode)
	}
	lines := make(chan string, 64)
	go func() {
		defer response.Body.Close()
		reader := bufio.NewReader(response.Body)
		for {
			line, err := reader.ReadString('\n')
			if err != nil {
				return
			}
			if strings.HasPrefix(line, "data: ") && strings.Contains(line, `"type":"session.upserted"`) {
				lines <- line
			}
		}
	}()
	return lines
}

func awaitUpsert(t *testing.T, lines <-chan string, id string, within time.Duration) {
	t.Helper()
	deadline := time.After(within)
	for {
		select {
		case line := <-lines:
			if strings.Contains(line, `"`+id+`"`) {
				return
			}
		case <-deadline:
			t.Fatalf("%s was not on the catalog stream within %s", id, within)
		}
	}
}

func newSessionCatalogFixture(t *testing.T) (*Daemon, *forkingSurface, <-chan string) {
	t.Helper()
	d, _, _, from, _ := daemonFixture(t)
	codex := &forkingSurface{newWatchingSurface(surface.KindCodex, func() []string { return []string{t.TempDir()} })}
	from.LastActive = time.Now().UTC()
	codex.added = []surface.Session{from}
	d.Surfaces = []surface.Surface{codex}
	runCatalogLoop(t, d)
	testkit.Eventually(t, "the first discovery pass", 10*time.Second, func() bool { return codex.lists.Load() >= 1 })
	return d, codex, catalogUpserts(t, d)
}

func TestAForkIsOnTheCatalogStreamWithinASecond(t *testing.T) {
	d, _, upserts := newSessionCatalogFixture(t)
	if response := runDashboardAction(t, d, `{"action":"session-fork","sessionId":"from"}`); response.Code != http.StatusOK {
		t.Fatalf("fork status=%d body=%s", response.Code, response.Body)
	}
	awaitUpsert(t, upserts, "from-fork", time.Second)
}

func TestASessionAnotherProcessRecordsIsOnTheCatalogStreamWithinASecond(t *testing.T) {
	d, codex, upserts := newSessionCatalogFixture(t)
	other, err := registry.Open(d.Registry.Path())
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { other.Close() })
	source := surface.Session{ID: "cli", Surface: surface.KindCodex, Cwd: t.TempDir()}
	fork, err := codex.ForkSession(context.Background(), &source, surface.ForkOptions{})
	if err != nil {
		t.Fatal(err)
	}
	if err := other.RecordObservedSession(*fork); err != nil {
		t.Fatal(err)
	}
	awaitUpsert(t, upserts, "cli-fork", time.Second)
}

func TestASessionTakenFromAHostThatDroppedItIsOnTheCatalogStreamWithinASecond(t *testing.T) {
	const hostID = "h0123456789ab"
	writers := map[string]func(*registry.Registry, surface.Session) error{
		"recorded": func(r *registry.Registry, s surface.Session) error { return r.RecordObservedSession(s) },
		"updated": func(r *registry.Registry, s surface.Session) error {
			return r.UpdateSession(s, registry.OwnedSessionUpdate(s, registry.SessionActivityFields))
		},
	}
	for name, write := range writers {
		t.Run(name, func(t *testing.T) {
			d, codex, upserts := newSessionCatalogFixture(t)
			other, err := registry.Open(d.Registry.Path())
			if err != nil {
				t.Fatal(err)
			}
			t.Cleanup(func() { other.Close() })
			if _, err := other.AddHost(registry.PairedHost{ID: hostID, Name: "peer", Endpoint: "https://peer.example.ts.net:7412", Address: "100.64.0.2", Token: "ahd_synthetic"}); err != nil {
				t.Fatal(err)
			}
			source := surface.Session{ID: name, Surface: surface.KindCodex, Cwd: t.TempDir()}
			fork, err := codex.ForkSession(context.Background(), &source, surface.ForkOptions{})
			if err != nil {
				t.Fatal(err)
			}
			entity := hostID + "::" + fork.ID
			if _, _, err := other.ApplyHostCatalogRow(hostID, registry.HostCatalogRow{Session: *fork, EntityID: entity, Projection: []byte(`{"id":"` + entity + `"}`)}); err != nil {
				t.Fatal(err)
			}
			if _, _, err := other.RemoveHostCatalogRow(hostID, fork.ID, entity, "gone"); err != nil {
				t.Fatal(err)
			}
			if err := write(other, *fork); err != nil {
				t.Fatal(err)
			}
			awaitUpsert(t, upserts, fork.ID, time.Second)
		})
	}
}
