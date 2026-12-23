package daemon

import (
	"context"
	"time"
)

// firstViewsWait bounds how long catalog discovery waits for the first views.
const firstViewsWait = 10 * time.Second

// buildFirstViews builds the overview, and the first pages the last run
// saved, from what the registry already holds, before catalog discovery
// competes with them for the catalog view and the CPU. The channel closes
// once they are built, or once firstViewsWait passes.
func (d *Daemon) buildFirstViews(ctx context.Context) <-chan struct{} {
	built := make(chan struct{})
	dashboard := d.dashboard.Load()
	if dashboard == nil {
		close(built)
		return built
	}
	started := time.Now()
	waitCtx, cancel := context.WithTimeout(ctx, firstViewsWait)
	done := make(chan struct{})
	building := dashboard.goWork(func(lifetime context.Context) {
		defer close(done)
		if _, err := d.awaitDashboardBuild(waitCtx, dashboard, dashboardBuildKey{}); err != nil {
			d.log.Printf("first overview: %s", err)
		} else {
			d.log.Printf("first overview: built after %s", time.Since(started).Round(time.Millisecond))
		}
		d.warmRestoredPages(lifetime)
	})
	watching := building && dashboard.goWork(func(context.Context) {
		defer close(built)
		defer cancel()
		select {
		case <-done:
			d.log.Printf("first views built in %s", time.Since(started).Round(time.Millisecond))
		case <-waitCtx.Done():
			d.log.Printf("first views not built after %s; discovery starts anyway", time.Since(started).Round(time.Millisecond))
		}
	})
	if !watching {
		cancel()
		close(built)
	}
	return built
}

// afterFirstViews runs work once the first views are built, unless the
// daemon stops first.
func afterFirstViews(ctx context.Context, built <-chan struct{}, work func(context.Context)) {
	select {
	case <-built:
		work(ctx)
	case <-ctx.Done():
	}
}
