package daemon

import (
	"context"
	"sync"
	"time"
)

// deliveryGrace is how long a stopping daemon lets a notification it has begun go out.
const deliveryGrace = 5 * time.Second

// backgroundWork owns the goroutines that outlive the call that starts them:
// announcements, withdrawals, queued commands and refreshes. Each one runs
// with the daemon's lifetime context, and stop cancels that context and
// returns once every one has finished, so none writes to the registry after
// the daemon has stopped. Work started after stop does not run.
type backgroundWork struct {
	ctx           context.Context
	cancel        context.CancelFunc
	delivery      context.Context
	cutDeliveries context.CancelFunc
	grace         time.Duration
	mu            sync.Mutex
	idle          *sync.Cond
	running       int
	delivering    int
	round         *workRound
	stopped       bool
}

type workRound struct{ running int }

func newBackgroundWork() *backgroundWork {
	ctx, cancel := context.WithCancel(context.Background())
	delivery, cut := context.WithCancel(context.Background())
	work := &backgroundWork{ctx: ctx, cancel: cancel, delivery: delivery, cutDeliveries: cut, grace: deliveryGrace, round: &workRound{}}
	work.idle = sync.NewCond(&work.mu)
	return work
}

// start reports false, without running work, once the daemon has stopped.
func (b *backgroundWork) start(work func(ctx context.Context)) bool {
	ctx, finish, ok := b.begin()
	if ok {
		go func() {
			defer finish()
			work(ctx)
		}()
	}
	return ok
}

// deliver starts work that nothing repeats after a restart: stop leaves it
// deliveryGrace to finish.
func (b *backgroundWork) deliver(work func(ctx context.Context)) bool {
	b.mu.Lock()
	defer b.mu.Unlock()
	if b.stopped {
		return false
	}
	ctx := b.delivery
	b.running++
	b.delivering++
	go func() {
		defer func() {
			b.mu.Lock()
			defer b.mu.Unlock()
			b.running--
			b.delivering--
			b.idle.Broadcast()
		}()
		work(ctx)
	}()
	return true
}

// run does work on the caller's goroutine as background work, so stop and
// wait cover it; it reports false, without running work, once stopped.
func (b *backgroundWork) run(work func(ctx context.Context)) bool {
	ctx, finish, ok := b.begin()
	if ok {
		defer finish()
		work(ctx)
	}
	return ok
}

func (b *backgroundWork) begin() (context.Context, func(), bool) {
	b.mu.Lock()
	defer b.mu.Unlock()
	if b.stopped {
		return nil, nil, false
	}
	round := b.round
	b.running++
	round.running++
	return b.ctx, func() {
		b.mu.Lock()
		defer b.mu.Unlock()
		b.running--
		round.running--
		b.idle.Broadcast()
	}, true
}

// awaitDeliveries returns once no delivery is going out, and cuts those still
// going after deliveryGrace.
func (b *backgroundWork) awaitDeliveries() {
	deadline := time.Now().Add(b.grace)
	late := time.AfterFunc(b.grace, func() {
		b.mu.Lock()
		defer b.mu.Unlock()
		b.idle.Broadcast()
	})
	defer late.Stop()
	b.mu.Lock()
	defer b.mu.Unlock()
	for b.delivering > 0 && time.Now().Before(deadline) {
		b.idle.Wait()
	}
	if b.delivering > 0 {
		b.cutDeliveries()
		b.delivery, b.cutDeliveries = context.WithCancel(context.Background())
	}
}

// restart ends the work running now, deliveries aside, and takes new work,
// which stop ends in turn.
func (b *backgroundWork) restart() {
	b.mu.Lock()
	defer b.mu.Unlock()
	ended := b.round
	b.cancel()
	b.ctx, b.cancel = context.WithCancel(context.Background())
	b.round = &workRound{}
	for ended.running > 0 {
		b.idle.Wait()
	}
}

func (b *backgroundWork) wait() {
	b.mu.Lock()
	defer b.mu.Unlock()
	for b.running > 0 {
		b.idle.Wait()
	}
}

func (b *backgroundWork) stop() {
	b.mu.Lock()
	b.stopped = true
	b.cancel()
	cut := time.AfterFunc(b.grace, b.cutDeliveries)
	b.mu.Unlock()
	defer cut.Stop()
	b.wait()
}
