package daemon

import (
	"context"
	"fmt"
	"strings"
	"time"
)

const slowOverviewPart = 100 * time.Millisecond

type overviewTimingKey struct{}

type overviewTiming struct {
	last time.Time
	slow []string
}

func timedOverview(ctx context.Context) (context.Context, *overviewTiming) {
	timing := &overviewTiming{last: time.Now()}
	return context.WithValue(ctx, overviewTimingKey{}, timing), timing
}

// overviewPart ends one part of an overview build, and the build itself once
// ctx has ended, since the registry's own reads do not take a context.
func overviewPart(ctx context.Context, name string) error {
	if timing, ok := ctx.Value(overviewTimingKey{}).(*overviewTiming); ok {
		now := time.Now()
		if took := now.Sub(timing.last); took >= slowOverviewPart {
			timing.slow = append(timing.slow, fmt.Sprintf("%s %s", name, took.Round(time.Millisecond)))
		}
		timing.last = now
	}
	return ctx.Err()
}

func (t *overviewTiming) String() string { return strings.Join(t.slow, ", ") }
