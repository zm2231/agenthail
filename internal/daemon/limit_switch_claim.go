package daemon

import (
	"sync"

	"github.com/zm2231/agenthail/internal/registry"
)

type limitSwitchClaims struct {
	mu        sync.Mutex
	switching map[string]bool
}

func (d *Daemon) claimLimitSwitch(sessionID, turnID string) (claimed, moving bool) {
	claims := &d.limitStops.claims
	claims.mu.Lock()
	defer claims.mu.Unlock()
	if claims.switching[sessionID] {
		return false, true
	}
	stop, found, err := d.Registry.LimitResumeFor(sessionID)
	if err != nil || !found || stop.State != registry.LimitResumeWaiting || turnID != "" && stop.TurnID != turnID {
		return false, false
	}
	if claims.switching == nil {
		claims.switching = map[string]bool{}
	}
	claims.switching[sessionID] = true
	return true, false
}

func (d *Daemon) unclaimLimitSwitch(sessionID string) {
	claims := &d.limitStops.claims
	claims.mu.Lock()
	delete(claims.switching, sessionID)
	claims.mu.Unlock()
}

func (d *Daemon) unlessLimitSwitching(sessionID string, change func()) bool {
	claims := &d.limitStops.claims
	claims.mu.Lock()
	defer claims.mu.Unlock()
	if claims.switching[sessionID] {
		return false
	}
	change()
	return true
}
