package daemon

import (
	"context"
	"net/http"
	"sync/atomic"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/httpdrain"
)

// Under -race, a start that shutdown does not order before its wait is reported.
func TestTheDashboardStopsOnlyOnceWorkStartedAsItStopsHasEnded(t *testing.T) {
	starts := map[string]func(*dashboardServer, func()) bool{
		"a view build": func(dashboard *dashboardServer, work func()) bool {
			version := dashboard.stateVersion.Add(1)
			ran := false
			dashboard.builds.await(context.Background(), dashboardBuildKey{version: version}, func() dashboardBuildKey {
				return dashboardBuildKey{version: version}
			}, func(dashboardBuildKey) (taggedDashboardState, error) {
				ran = true
				work()
				return taggedDashboardState{}, nil
			})
			return ran
		},
		"background work": func(dashboard *dashboardServer, work func()) bool {
			return dashboard.goWork(func(context.Context) { work() })
		},
	}
	for name, start := range starts {
		t.Run(name, func(t *testing.T) {
			ctx, cancel := context.WithCancelCause(context.Background())
			dashboard := &dashboardServer{ctx: ctx, cancel: cancel, server: httpdrain.New(&http.Server{})}
			release, asking := make(chan struct{}), make(chan struct{})
			var began, ended atomic.Bool
			go func() {
				close(asking)
				start(dashboard, func() {
					began.Store(true)
					<-release
					ended.Store(true)
				})
			}()
			<-asking
			// No signal once the work has started: the daemon's shutdown gets none
			// either. The pause only lets it start first, as it would in the daemon.
			time.Sleep(50 * time.Millisecond)
			time.AfterFunc(50*time.Millisecond, func() { close(release) })
			if held := dashboard.shutdown(testStopGrace); len(held) != 0 {
				t.Fatalf("held=%+v", held)
			}
			if began.Load() != ended.Load() {
				t.Fatal("the dashboard stopped while work it started still ran")
			}
			if start(dashboard, func() { t.Error("work ran after the dashboard stopped") }) {
				t.Fatal("work was started after the dashboard stopped; want it refused")
			}
		})
	}
}
