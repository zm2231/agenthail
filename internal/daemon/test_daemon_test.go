package daemon

import (
	"context"
	"net/http/httptest"
	"sync"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

// newTestDaemon is New for a test that drives the daemon's passes itself.
// Run stops the session sources and waits for the queue workers those passes
// start before it returns; a test has no Run, so its cleanup does both
// instead, before the cleanups registered earlier close the registry they
// write to and before a later test changes the timers a source reads. It
// also closes the voice service the daemon's dashboard handler started, which
// only a dashboard shutdown closes otherwise.
func newTestDaemon(t testing.TB, r *registry.Registry, surfaces []surface.Surface) *Daemon {
	d := New(r, surfaces)
	d.contexts.wait, d.contexts.poll = 300*time.Millisecond, 10*time.Millisecond
	t.Cleanup(d.sources.shutdown)
	t.Cleanup(func() { d.background.stop(time.Second) })
	t.Cleanup(func() {
		if service := d.voice.Load(); service != nil {
			service.Close()
		}
	})
	return d
}

func TestTestSessionSourcesStopWhenTheTestEnds(t *testing.T) {
	var managers []*sessionSourceManager
	t.Run("holds sources", func(t *testing.T) {
		d, reg, fake, from, to := daemonFixture(t)
		replacement := newTestSourceManager(t, reg)
		managers = append(managers, d.sources, replacement)
		if _, err := d.sources.hold(&from, fake, "test"); err != nil {
			t.Fatal(err)
		}
		d.sources = replacement
		if _, err := replacement.hold(&to, fake, "test"); err != nil {
			t.Fatal(err)
		}
	})
	for index, manager := range managers {
		manager.mu.Lock()
		running, closed := len(manager.sources), manager.closed
		manager.mu.Unlock()
		if running != 0 || !closed {
			t.Fatalf("manager %d after the test ended: %d sources running, closed=%v", index, running, closed)
		}
	}
}

// newTestSourceManager is a session source manager for a test. Its cleanup
// shuts the sources down before the cleanups registered earlier close the
// registry they write to.
func newTestSourceManager(t testing.TB, r *registry.Registry) *sessionSourceManager {
	manager := newSessionSourceManager(r)
	t.Cleanup(manager.shutdown)
	return manager
}

// scanAndRelay runs a scan and waits for every session it observes.
func (d *Daemon) scanAndRelay(ctx context.Context) { <-d.planScan(ctx) }

// serveTestDaemon runs d with a dashboard served over httptest. stop, which
// the test's cleanup also calls, returns once Run and every dashboard build it
// left behind have stopped, so a test may reopen or close the registry after.
func serveTestDaemon(t testing.TB, d *Daemon) (*httptest.Server, func()) {
	dashboard := newDashboardServer("", e2eToken)
	server := httptest.NewServer(d.dashboardHandler(dashboard))
	ctx, cancel := context.WithCancel(context.Background())
	stopped := make(chan struct{})
	go func() {
		defer close(stopped)
		_ = d.Run(ctx)
	}()
	var once sync.Once
	stop := func() {
		once.Do(func() {
			cancel()
			<-stopped
			server.Close()
			dashboard.stopWork()
		})
	}
	t.Cleanup(stop)
	return server, stop
}

const testStopGrace = 5 * time.Second

func stopping(stop func(time.Duration)) func() { return func() { stop(testStopGrace) } }
