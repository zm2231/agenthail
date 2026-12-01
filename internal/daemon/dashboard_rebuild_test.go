package daemon

import (
	"net/http"
	"net/http/httptest"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
)

type gatedCapabilities struct {
	*daemonSurface
	calls   atomic.Int32
	release chan struct{}
}

func (g *gatedCapabilities) Capabilities() surface.Capabilities {
	g.calls.Add(1)
	<-g.release
	return g.daemonSurface.Capabilities()
}

func TestConcurrentSnapshotReadsShareOneRebuild(t *testing.T) {
	d, _, fake, dashboard, handler, _ := baseFixture(t)
	gated := &gatedCapabilities{daemonSurface: fake, release: make(chan struct{})}
	d.Surfaces = []surface.Surface{gated}
	close(gated.release)
	if code := getSnapshot(t, handler, "/api/v1/projects/activity", "").Code; code != http.StatusOK {
		t.Fatalf("status %d", code)
	}
	perBuild := gated.calls.Swap(0)
	gated.release = make(chan struct{})
	dashboard.invalidate()
	const readers = 6
	var wg sync.WaitGroup
	codes := make([]int, readers)
	for i := range readers {
		wg.Go(func() { codes[i] = getSnapshot(t, handler, "/api/v1/projects/activity", "").Code })
	}
	for deadline := time.Now().Add(time.Second); gated.calls.Load() < readers && time.Now().Before(deadline); {
		time.Sleep(5 * time.Millisecond)
	}
	close(gated.release)
	wg.Wait()
	for i, code := range codes {
		if code != http.StatusOK {
			t.Fatalf("reader %d: status %d", i, code)
		}
	}
	if calls := gated.calls.Load(); calls != perBuild {
		t.Fatalf("%d concurrent reads asked the surface %d times, one build asks it %d times", readers, calls, perBuild)
	}
}

func TestReadsOfAnAgedOutSnapshotShareOneRefresh(t *testing.T) {
	d, _, fake, _, handler, _ := baseFixture(t)
	gated := &gatedCapabilities{daemonSurface: fake, release: make(chan struct{})}
	d.Surfaces = []surface.Surface{gated}
	close(gated.release)
	if code := getSnapshot(t, handler, "/api/v1/projects/activity", "").Code; code != http.StatusOK {
		t.Fatalf("status %d", code)
	}
	perBuild := gated.calls.Swap(0)
	gated.release = make(chan struct{})
	ttl := dashboardStateCacheTTL
	t.Cleanup(func() { dashboardStateCacheTTL = ttl })
	dashboardStateCacheTTL = time.Second
	time.Sleep(dashboardStateCacheTTL + 100*time.Millisecond)
	const readers = 6
	var wg sync.WaitGroup
	wg.Go(func() { getSnapshot(t, handler, "/api/v1/projects/activity", "") })
	for deadline := time.Now().Add(5 * time.Second); gated.calls.Load() == 0 && time.Now().Before(deadline); {
		time.Sleep(5 * time.Millisecond)
	}
	for range readers - 1 {
		wg.Go(func() { getSnapshot(t, handler, "/api/v1/projects/activity", "") })
	}
	time.Sleep(100 * time.Millisecond)
	close(gated.release)
	wg.Wait()
	if calls := gated.calls.Load(); calls != perBuild {
		t.Fatalf("%d reads of an aged-out snapshot asked the surface %d times, one refresh asks it %d times", readers, calls, perBuild)
	}
}

type firstBuildHeld struct {
	*daemonSurface
	calls   atomic.Int32
	held    chan struct{}
	release chan struct{}
}

func (f *firstBuildHeld) Capabilities() surface.Capabilities {
	if f.calls.Add(1) == 1 {
		close(f.held)
		<-f.release
	}
	return f.daemonSurface.Capabilities()
}

func TestAReadAfterAChangeDuringARebuildGetsTheNewerState(t *testing.T) {
	d, _, fake, dashboard, handler, _ := baseFixture(t)
	held := &firstBuildHeld{daemonSurface: fake, held: make(chan struct{}), release: make(chan struct{})}
	d.Surfaces = []surface.Surface{held}
	older := make(chan *httptest.ResponseRecorder, 1)
	go func() { older <- getSnapshot(t, handler, "/api/v1/snapshot", "") }()
	<-held.held
	dashboard.invalidate()
	newer := make(chan *httptest.ResponseRecorder, 1)
	go func() { newer <- getSnapshot(t, handler, "/api/v1/snapshot", "") }()
	close(held.release)
	if read := <-older; read.Code != http.StatusOK {
		t.Fatalf("older read: status %d", read.Code)
	}
	read := <-newer
	tag := read.Header().Get("ETag")
	if read.Code != http.StatusOK || tag == "" {
		t.Fatalf("newer read: status=%d etag=%q", read.Code, tag)
	}
	calls := held.calls.Load()
	if again := getSnapshot(t, handler, "/api/v1/snapshot", tag); again.Code != http.StatusNotModified || held.calls.Load() != calls {
		t.Fatalf("after both builds finished: status=%d etag=%q, want the newer state %q served from the cache", again.Code, again.Header().Get("ETag"), tag)
	}
}
