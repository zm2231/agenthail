package daemon

import (
	"fmt"
	"strings"
	"sync"
	"time"

	"github.com/zm2231/agenthail/internal/httpdrain"
)

const (
	slowStopStep = 100 * time.Millisecond
	stampFormat  = "15:04:05.000"
)

// Each step of a stop ends at a time counted from the signal, so slow steps
// cannot add up. launchd kills a daemon whose plist sets no ExitTimeOut 5 s
// after the signal, and Homebrew writes its own plist.
const (
	pushesBy     = 1500 * time.Millisecond
	loopsBy      = 2 * time.Second
	deliveriesBy = 2500 * time.Millisecond
	savedViewsBy = 2750 * time.Millisecond
	serversBy    = 3750 * time.Millisecond
	peersBy      = 4250 * time.Millisecond
	stopBy       = 4500 * time.Millisecond

	// What a step cuts at the end of its grace gets this long to return.
	stopSettle = 250 * time.Millisecond
	// A step that begins past its time, after slow ones, still gets this long.
	stopLeast = 100 * time.Millisecond
)

type stopSteps struct {
	signal time.Time
	slow   []string
	logf   func(string, ...any)
}

func (s *stopSteps) left(by time.Duration) time.Duration {
	return max(0, by-time.Since(s.signal))
}

// do tells step how long it may let its work go on, and leaves behind a step
// still running at by: the service manager would end the whole stop instead.
func (s *stopSteps) do(name string, by time.Duration, step func(grace time.Duration)) {
	began := time.Now()
	done := make(chan struct{})
	go func() {
		defer close(done)
		step(s.left(by - stopSettle))
	}()
	select {
	case <-done:
	case <-time.After(max(s.left(by), min(stopLeast, s.left(stopBy)))):
		s.logf("stop: %s was still running %s after the signal and is left behind", name, time.Since(s.signal).Round(time.Millisecond))
	}
	if took := time.Since(began); took >= slowStopStep {
		s.slow = append(s.slow, fmt.Sprintf("%s %s", name, took.Round(time.Millisecond)))
	}
}

// untimed is a step that ends as soon as its work sees it was canceled.
func untimed(step func()) func(time.Duration) { return func(time.Duration) { step() } }

func (s *stopSteps) String() string {
	line := fmt.Sprintf("%s after the signal at %s", time.Since(s.signal).Round(time.Millisecond), s.signal.Format(stampFormat))
	if len(s.slow) > 0 {
		line += "; slow steps: " + strings.Join(s.slow, ", ")
	}
	return line
}

func (d *Daemon) closeServer(server *httpdrain.Server, grace time.Duration) {
	d.logHeld(server.Close(errDaemonStopping, grace))
}

func (d *Daemon) logHeld(held []httpdrain.Held) {
	for _, call := range held {
		outcome := "finished"
		if call.Cut {
			outcome = "cut"
		}
		d.log.Printf("stop: %s held the close for %s and was %s", call.Name, call.Took.Round(time.Millisecond), outcome)
	}
}

func together(grace time.Duration, steps ...func(time.Duration)) {
	var running sync.WaitGroup
	for _, step := range steps {
		running.Go(func() { step(grace) })
	}
	running.Wait()
}
