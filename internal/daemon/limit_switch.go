package daemon

import (
	"context"
	"os"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/daemon/usage"
	"github.com/zm2231/agenthail/internal/dashconfig"
	"github.com/zm2231/agenthail/internal/proxyacct"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

// limitMoveLead is how far a stop's own reset must lie ahead for a move to
// another root to be worth more than waiting for it.
const limitMoveLead = 15 * time.Minute

// moveAfterLimitEnabled reads the host's setting; it is on unless turned off.
func (d *Daemon) moveAfterLimitEnabled() bool {
	config, err := dashconfig.Load()
	if err != nil {
		d.log.Printf("read move after limit setting: %s", err)
		return true
	}
	return config.MovesAfterLimit()
}

// proxyView is the host's Claude config roots and the cached accounts of
// each readable proxy, read once for every stop a pass looks at. It writes
// nothing to any proxy.
type proxyView struct {
	roots    []surface.ClaudeConfigRoot
	readings map[string]*usage.ProxyReading
}

func (d *Daemon) readProxyView(now time.Time) proxyView {
	view := proxyView{roots: d.currentClaudeConfigRoots(), readings: map[string]*usage.ProxyReading{}}
	home, err := os.UserHomeDir()
	if err != nil {
		return view
	}
	configs, err := surface.ConfiguredProxies(home)
	if err != nil {
		return view
	}
	for _, config := range configs {
		if reading := d.proxyUsage.Cached(config, now); reading != nil && reading.Err == nil {
			view.readings[config.Name] = reading
		}
	}
	return view
}

// room reports whether the named proxy would route new work for a session
// now, by the proxy's own selection: some Claude account it would pick is
// live and under every ceiling that binds the session's model. An unread or
// unreadable proxy has no room.
func (v proxyView) room(name string, fable bool, now time.Time) bool {
	reading := v.readings[name]
	if reading == nil {
		return false
	}
	if _, full := proxyacct.Full(reading.Accounts, now, fable); full {
		return false
	}
	_, ok := proxyacct.Pick(reading.Accounts, "claude", now, fable)
	return ok
}

// proxyRootsBut is the usable roots that run through a proxy, in order, other
// than from and any root through from's own proxy, which reach the same
// accounts.
func (v proxyView) proxyRootsBut(from string) []surface.ClaudeConfigRoot {
	own, _ := surface.ClaudeConfigRootFor(v.roots, from)
	var out []surface.ClaudeConfigRoot
	for _, root := range v.roots {
		if root.Proxy == "" || root.Error != "" || root.Missing || surface.SameClaudeRoot(root.Root, from) || own.Proxy != "" && root.Proxy == own.Proxy {
			continue
		}
		out = append(out, root)
	}
	return out
}

// rootWithRoom is the first of proxyRootsBut whose proxy has room for a
// session of that model.
func (v proxyView) rootWithRoom(from string, fable bool, now time.Time) (surface.ClaudeConfigRoot, bool) {
	for _, root := range v.proxyRootsBut(from) {
		if v.room(root.Proxy, fable, now) {
			return root, true
		}
	}
	return surface.ClaudeConfigRoot{}, false
}

func fableModel(model string) bool {
	return strings.Contains(strings.ToLower(model), "fable")
}

// limitMoveTarget is the proxy root with room a waiting stop moves to on its
// own: only a session the Claude host runs, never a coordinator, never from a
// proxy root, whose proxy already picks among its accounts, and not when the
// stop's own reset is close.
func (d *Daemon) limitMoveTarget(view proxyView, stop registry.LimitResume, now time.Time) (surface.ClaudeConfigRoot, bool) {
	session, err := d.Registry.Session(stop.SessionID)
	if err != nil || session.RuntimeKind != surface.RuntimeClaudeHost {
		return surface.ClaudeConfigRoot{}, false
	}
	if own, _ := surface.ClaudeConfigRootFor(view.roots, stop.AccountKey); own.Proxy != "" {
		return surface.ClaudeConfigRoot{}, false
	}
	if !stop.ResetsAt.IsZero() && stop.ResetsAt.Sub(now) < limitMoveLead {
		return surface.ClaudeConfigRoot{}, false
	}
	if _, lead, err := d.Registry.CoordinatorOfSession(stop.SessionID); err != nil || lead {
		return surface.ClaudeConfigRoot{}, false
	}
	return view.rootWithRoom(stop.AccountKey, fableModel(session.ConfiguredModel), now)
}

func (d *Daemon) sessionIsFable(sessionID string) bool {
	session, err := d.Registry.Session(sessionID)
	return err == nil && fableModel(session.ConfiguredModel)
}

// moveLimitedSession moves a waiting session to a proxy root with room, in
// the background so a slow move holds up no other stop; the move resumes it
// there. A move that fails counts as the stop's attempt, so it is not tried
// again for that stop. It reports whether it acted.
func (d *Daemon) moveLimitedSession(stop registry.LimitResume, root surface.ClaudeConfigRoot, now time.Time) bool {
	claimed, _ := d.claimLimitMove(stop.SessionID, stop.TurnID)
	if !claimed {
		return false
	}
	d.log.Printf("move %s from %s to %s: its usage limit stopped it and the %s proxy has room", d.resolveDisplay(stop.SessionID), stop.AccountKey, root.Name, root.Proxy)
	started := d.background.start(func(ctx context.Context) {
		defer d.unclaimLimitMove(stop.SessionID)
		if _, err := d.moveSessionToRoot(ctx, sessionMoveRequest{SessionID: stop.SessionID, Root: root.Name}); err != nil {
			d.log.Printf("move %s after its usage limit: %s", d.resolveDisplay(stop.SessionID), err)
			if _, err := d.Registry.CountLimitAttempt(stop.SessionID, stop.TurnID, now); err != nil {
				d.log.Printf("count the move of %s: %s", d.resolveDisplay(stop.SessionID), err)
			}
			d.limitStopChanged(stop.SessionID)
		}
	})
	if !started {
		d.unclaimLimitMove(stop.SessionID)
	}
	return started
}
