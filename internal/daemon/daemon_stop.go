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

type stopSteps struct {
	signal time.Time
	slow   []string
}

func (s *stopSteps) do(name string, step func()) {
	began := time.Now()
	step()
	if took := time.Since(began); took >= slowStopStep {
		s.slow = append(s.slow, fmt.Sprintf("%s %s", name, took.Round(time.Millisecond)))
	}
}

func (s *stopSteps) String() string {
	line := fmt.Sprintf("%s after the signal at %s", time.Since(s.signal).Round(time.Millisecond), s.signal.Format(stampFormat))
	if len(s.slow) > 0 {
		line += "; slow steps: " + strings.Join(s.slow, ", ")
	}
	return line
}

func (d *Daemon) closeServer(server *httpdrain.Server) {
	d.logHeld(server.Close(errDaemonStopping))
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

func together(steps ...func()) {
	var running sync.WaitGroup
	for _, step := range steps {
		running.Go(step)
	}
	running.Wait()
}
