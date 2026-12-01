package daemon

import (
	"context"
	"time"
)

// firstOverviewWait bounds how long discovery and the startup sweeps wait for
// the first overview.
const firstOverviewWait = 10 * time.Second

// buildFirstOverview builds the overview from what the registry already holds
// before catalog discovery and the startup sweeps compete with it for the
// CPU, so the apps get an answer soon after a restart. The channel closes
// once it is built, or once firstOverviewWait passes.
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
		if _, _, err := d.cachedDashboardState(waitCtx, dashboard, false); err != nil {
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
