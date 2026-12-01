package daemon

import (
	"context"
	"time"
)

// firstOverviewWait bounds how long catalog discovery waits for the first
// overview.
const firstOverviewWait = 10 * time.Second

// buildFirstOverview builds the overview from what the registry already holds
// before catalog discovery competes with it for the catalog view and the CPU.
// The channel closes once it is built, or once firstOverviewWait passes.
func (d *Daemon) buildFirstOverview(ctx context.Context) <-chan struct{} {
	built := make(chan struct{})
	dashboard := d.dashboard.Load()
	if dashboard == nil {
		close(built)
		return built
	}
	go func() {
		defer close(built)
		waitCtx, cancel := context.WithTimeout(ctx, firstOverviewWait)
		defer cancel()
		started := time.Now()
		if _, err := d.awaitDashboardBuild(waitCtx, dashboard, dashboardBuildKey{}); err != nil {
			d.log.Printf("first overview: %s after %s; discovery starts anyway", err, time.Since(started).Round(time.Millisecond))
			return
		}
		d.log.Printf("first overview built in %s", time.Since(started).Round(time.Millisecond))
	}()
	return built
}

// afterFirstOverview runs work once the first overview is built, unless the
// daemon stops first.
func afterFirstOverview(ctx context.Context, built <-chan struct{}, work func(context.Context)) {
	select {
	case <-built:
		work(ctx)
	case <-ctx.Done():
	}
}
