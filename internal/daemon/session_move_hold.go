package daemon

import (
	"sync"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
)

// moveHolds keeps a session current while a move on this daemon holds it:
// from stopping its process until the move ends. A move that starts the
// session again, here or under another account, holds it until a discovery
// pass that listed it after the restart has published it, so its row never
// shows the stopped process in between. Passes that started after the restart
// and still miss it end the hold once discovery would count it omitted.
type moveHolds struct {
	mu    sync.Mutex
	holds map[string]*moveHold
}

type moveHold struct {
	surface   surface.SurfaceKind
	moves     int
	restarted time.Time
	missed    int
}

func (h *moveHolds) hold(id string, kind surface.SurfaceKind) {
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.holds == nil {
		h.holds = map[string]*moveHold{}
	}
	held := h.holds[id]
	if held == nil {
		held = &moveHold{surface: kind}
		h.holds[id] = held
	}
	held.moves++
}

func (h *moveHolds) restartedAt(id string, at time.Time) {
	h.mu.Lock()
	defer h.mu.Unlock()
	if held := h.holds[id]; held != nil {
		held.restarted, held.missed = at, 0
	}
}

func (h *moveHolds) end(id string) {
	h.mu.Lock()
	defer h.mu.Unlock()
	held := h.holds[id]
	if held == nil {
		return
	}
	held.moves--
	if held.moves == 0 && held.restarted.IsZero() {
		delete(h.holds, id)
	}
}

// passed ends the holds on kind's restarted sessions that a pass listing seen
// at listedAt has published.
func (h *moveHolds) passed(kind surface.SurfaceKind, listedAt time.Time, seen map[string]struct{}) {
	h.mu.Lock()
	defer h.mu.Unlock()
	for id, held := range h.holds {
		if held.surface != kind || held.moves > 0 || held.restarted.IsZero() || !held.restarted.Before(listedAt) {
			continue
		}
		if _, listed := seen[id]; !listed {
			if held.missed++; held.missed < catalogOmissionThreshold {
				continue
			}
		}
		delete(h.holds, id)
	}
}

// seenWith is seen and every session of kind a move holds: a held session's
// process is stopped, so a pass that misses it has not lost it.
func (h *moveHolds) seenWith(kind surface.SurfaceKind, seen map[string]struct{}) map[string]struct{} {
	h.mu.Lock()
	defer h.mu.Unlock()
	kept := make(map[string]struct{}, len(seen)+len(h.holds))
	for id := range seen {
		kept[id] = struct{}{}
	}
	for id, held := range h.holds {
		if held.surface == kind {
			kept[id] = struct{}{}
		}
	}
	return kept
}

func (h *moveHolds) has(id string) bool {
	h.mu.Lock()
	defer h.mu.Unlock()
	_, held := h.holds[id]
	return held
}

// movingSessions is every local session a move holds: one with a move out
// that has not finished, or one a move on this daemon holds.
func (d *Daemon) movingSessions() (map[string]bool, error) {
	moves, err := d.Registry.UnfinishedMovesOut()
	if err != nil {
		return nil, err
	}
	moving := make(map[string]bool, len(moves))
	for id := range moves {
		moving[id] = true
	}
	d.moveHolds.mu.Lock()
	for id := range d.moveHolds.holds {
		moving[id] = true
	}
	d.moveHolds.mu.Unlock()
	return moving, nil
}
