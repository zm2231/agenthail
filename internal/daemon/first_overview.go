package daemon

import (
	"context"
	"time"
)

const firstOverviewWait = 10 * time.Second

// The overview and catalog discovery compete for the catalog view, so
// discovery waits for the returned channel.
func (d *Daemon) buildFirstOverview(ctx context.Context) <-chan struct{} {
	built := make(chan struct{})
	dashboard := d.dashboard.Load()
	building := dashboard != nil && dashboard.goWork(func(context.Context) {
		defer close(built)
		started := time.Now()
		waitCtx, cancel := context.WithTimeout(ctx, firstOverviewWait)
		defer cancel()
		_, err := d.awaitDashboardBuild(waitCtx, dashboard, dashboardBuildKey{})
		took := time.Since(started).Round(time.Millisecond)
		if err != nil {
			d.log.Printf("first overview: %s after %s; discovery starts anyway", err, took)
			return
		}
		d.log.Printf("first overview: built after %s", took)
	})
	if !building {
		close(built)
	}
	return built
}

func afterFirstOverview(ctx context.Context, built <-chan struct{}, work func(context.Context)) {
	select {
	case <-built:
		work(ctx)
	case <-ctx.Done():
	}
}
