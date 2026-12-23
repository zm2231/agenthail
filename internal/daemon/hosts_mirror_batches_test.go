package daemon

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"net/http/httptest"
	"slices"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/registry/registrytest"
)

func TestAPairedHostsSessionsAreNeverListedWithoutTheirLead(t *testing.T) {
	d, r, _, fake, host := batchedHost(t)
	ids := make([]string, 4*hostRowBatch)
	for i := range ids {
		ids[i] = fmt.Sprintf("remote-%03d", i)
	}
	lead := ids[len(ids)/2]
	fake.respond(ids, []string{}, 1)
	fake.snapshot["coordinators"] = []registry.CoordinatorEntry{{ProjectID: widgetProject, ProjectRoot: "/home/dev/widget", Name: "widget-lead", Surface: "codex", SessionID: lead, ChangedAt: time.Now()}}
	connect := func() {
		if _, err := d.reconcileHost(context.Background(), host); err != nil {
			t.Error(err)
		}
	}
	for _, phase := range []struct {
		what   string
		change func()
		listed int
	}{
		{"first connect", connect, len(ids)},
		{"going down", func() { d.markHostDown(context.Background(), host, errors.New("synthetic outage")) }, 0},
		{"reconnect", connect, len(ids)},
	} {
		reading, done, seen := make(chan struct{}), make(chan struct{}), make(chan error, 1)
		partial := 0
		go func() {
			for first := true; ; first = false {
				rows, err := r.LiveHostSessions()
				if err == nil && len(rows) != 0 {
					var leads []registry.CoordinatorSpec
					leads, err = r.ProjectCoordinators(widgetProject)
					listed := slices.ContainsFunc(rows, func(row registry.HostSessionRef) bool { return row.ID == lead })
					if err == nil && (!listed || len(leads) != 1) {
						err = fmt.Errorf("%d sessions were listed with the lead's session listed=%v and leads %v", len(rows), listed, leads)
					}
					if len(rows) < len(ids) {
						partial++
					}
				}
				if first {
					close(reading)
				}
				select {
				case <-done:
					seen <- err
					return
				default:
				}
				if err != nil {
					seen <- err
					return
				}
				time.Sleep(time.Millisecond)
			}
		}()
		<-reading
		phase.change()
		close(done)
		if err := <-seen; err != nil {
			t.Fatalf("%s: %v", phase.what, err)
		}
		if partial == 0 {
			t.Fatalf("%s: no list was read between two batches", phase.what)
		}
		if rows, err := r.LiveHostSessions(); err != nil || len(rows) != phase.listed {
			t.Fatalf("%s: %d sessions listed, err=%v", phase.what, len(rows), err)
		}
	}
}

func batchedHost(t *testing.T) (*Daemon, *registry.Registry, *sql.DB, *retiredHost, *pairedHost) {
	t.Helper()
	allowLoopbackHosts(t)
	t.Setenv("HOME", t.TempDir())
	path := registrytest.Path(t)
	r, err := registry.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = r.Close() })
	raw, err := sql.Open("sqlite", path)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = raw.Close() })
	fake := &retiredHost{}
	server := httptest.NewTLSServer(fake)
	t.Cleanup(server.Close)
	record, err := r.AddHost(registry.PairedHost{ID: "h0123456789ab", Name: "peer", Endpoint: server.URL, Address: "127.0.0.1", Token: "synthetic"})
	if err != nil {
		t.Fatal(err)
	}
	client, err := hosts.NewClient(server.URL, "127.0.0.1", "synthetic", hosts.ClientOptions{RootCAs: testRoots(server)})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := client.Version(context.Background()); err != nil {
		t.Fatal(err)
	}
	return newTestDaemon(t, r, nil), r, raw, fake, &pairedHost{record: record, client: client}
}

func TestAConnectThatFailsPartWayKeepsWhatItStoredAndRemovesNothing(t *testing.T) {
	d, r, raw, fake, host := batchedHost(t)
	fake.respond([]string{"omitted"}, []string{}, 1)
	if _, err := d.reconcileHost(context.Background(), host); err != nil {
		t.Fatal(err)
	}
	ids := make([]string, 3*hostRowBatch)
	for i := range ids {
		ids[i] = fmt.Sprintf("remote-%03d", i)
	}
	if _, err := raw.Exec(`CREATE TRIGGER fail_batch BEFORE INSERT ON sessions WHEN NEW.id='` + ids[hostRowBatch+5] + `' BEGIN SELECT RAISE(ROLLBACK,'synthetic failure'); END`); err != nil {
		t.Fatal(err)
	}
	fake.respond(ids, []string{}, 2)
	if _, err := d.reconcileHost(context.Background(), host); err == nil {
		t.Fatal("a connect whose second batch failed reported success")
	}
	held, err := r.HostCatalogRowIDs(host.record.ID)
	if err != nil || len(held) != hostRowBatch+1 || !slices.Contains(held, "omitted") || !slices.Contains(held, ids[0]) {
		t.Fatalf("held %d rows=%v err=%v, want the first batch and the row held before", len(held), held, err)
	}
	if _, err := raw.Exec(`DROP TRIGGER fail_batch`); err != nil {
		t.Fatal(err)
	}
	if _, err := d.reconcileHost(context.Background(), host); err != nil {
		t.Fatal(err)
	}
	if held, err := r.HostCatalogRowIDs(host.record.ID); err != nil || len(held) != len(ids) || slices.Contains(held, "omitted") {
		t.Fatalf("held %d rows after the retry, err=%v", len(held), err)
	}
}

func TestOtherWritesGetInWhileAPairedHostsSessionsAreStored(t *testing.T) {
	d, r, _, fake, host := batchedHost(t)
	ids := make([]string, 8*hostRowBatch)
	for i := range ids {
		ids[i] = fmt.Sprintf("remote-%03d", i)
	}
	fake.respond(ids, []string{}, 1)
	stored := func() int {
		rows, err := r.LiveHostSessions()
		if err != nil {
			t.Error(err)
		}
		return len(rows)
	}
	during := make(chan int, 1)
	go func() {
		for stored() == 0 {
			time.Sleep(time.Millisecond)
		}
		d.catalog.mu.Lock()
		err := r.RecordHostContact(host.record.ID, hostStateConnected, "", true)
		d.catalog.mu.Unlock()
		if err != nil {
			t.Error(err)
		}
		during <- stored()
	}()
	if _, err := d.reconcileHost(context.Background(), host); err != nil {
		t.Fatal(err)
	}
	if count := <-during; count >= len(ids) {
		t.Fatalf("a write waited until all %d sessions were stored", count)
	}
}

func TestStoringAPairedHostsSessionsStopsWhenTheDaemonDoes(t *testing.T) {
	d, r, _, fake, host := batchedHost(t)
	fake.respond([]string{"omitted"}, []string{}, 1)
	if _, err := d.reconcileHost(context.Background(), host); err != nil {
		t.Fatal(err)
	}
	ids := make([]string, 8*hostRowBatch)
	for i := range ids {
		ids[i] = fmt.Sprintf("remote-%03d", i)
	}
	fake.respond(ids, []string{}, 2)
	listed := func() int {
		rows, err := r.LiveHostSessions()
		if err != nil {
			t.Error(err)
		}
		return len(rows)
	}
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	go func() {
		for listed() == 1 {
			time.Sleep(time.Millisecond)
		}
		cancel()
	}()
	if _, err := d.reconcileHost(ctx, host); !errors.Is(err, context.Canceled) {
		t.Fatalf("a connect that was stopped returned %v", err)
	}
	held, err := r.HostCatalogRowIDs(host.record.ID)
	if err != nil || len(held) > len(ids) || !slices.Contains(held, "omitted") {
		t.Fatalf("held %d rows after stopping, err=%v", len(held), err)
	}
	if _, err := d.reconcileHost(context.Background(), host); err != nil {
		t.Fatal(err)
	}
	d.markHostDown(ctx, host, errors.New("synthetic outage"))
	if count := listed(); count != len(ids)-hostRowBatch {
		t.Fatalf("%d sessions still available after stopping, want all but one batch", count)
	}
}
