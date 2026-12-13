package daemon

import (
	"context"
	"fmt"
	"net/http"
	"os"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/daemon/usage"
	"github.com/zm2231/agenthail/internal/dashconfig"
	"github.com/zm2231/agenthail/internal/proxyacct"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

// limitSwitchLead is how far a stop's own reset must lie ahead for a switch
// to another account to be worth more than waiting for it.
const limitSwitchLead = 15 * time.Minute

func (d *Daemon) switchAfterLimitEnabled() bool {
	config, err := dashconfig.Load()
	if err != nil {
		d.log.Printf("read switch after limit setting: %s", err)
		return true
	}
	return config.SwitchesAfterLimit()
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
	for _, config := range d.configuredProxies() {
		if reading := d.proxyUsage.Cached(config, now); reading != nil && reading.Err == nil {
			view.readings[config.Name] = reading
		}
	}
	return view
}

// rootProxy is the proxy the named or given root runs through, "" for a
// directly signed-in or unknown one.
func (v proxyView) rootProxy(choice string) string {
	home, err := os.UserHomeDir()
	if err != nil {
		return ""
	}
	path, err := surface.ResolveClaudeConfigRoot(home, choice)
	if err != nil {
		return ""
	}
	root, _ := surface.ClaudeConfigRootFor(v.roots, path)
	return root.Proxy
}

func fableModel(model string) bool {
	return strings.Contains(strings.ToLower(model), "fable")
}

// limitSwitch is the account of a stopped session's own proxy it can go on
// in: the one that proxy would pick among the rest, when that one has room
// for the session's model. A session on no proxy has none.
type limitSwitch struct {
	session *surface.Session
	route   accountRoute
	current accountChoice
	target  proxyacct.Account
}

func (d *Daemon) limitSwitchTarget(view proxyView, sessionID string, now time.Time) (limitSwitch, bool) {
	session, err := d.Registry.Session(sessionID)
	if err != nil {
		return limitSwitch{}, false
	}
	route := d.sessionAccountRoute(session)
	if !route.routed() {
		return limitSwitch{}, false
	}
	current, err := d.sessionAccount(session, route)
	if err != nil {
		return limitSwitch{}, false
	}
	reading := view.readings[route.Proxy.Name]
	if reading == nil {
		return limitSwitch{}, false
	}
	var others []proxyacct.Account
	for _, account := range reading.Accounts {
		if account.Provider == route.Provider && (current.Pin == nil || account.ID != current.Pin.Account) {
			others = append(others, account)
		}
	}
	fable := fableModel(session.ConfiguredModel)
	if _, full := proxyacct.Full(others, now, fable); full {
		return limitSwitch{}, false
	}
	target, ok := proxyacct.Pick(others, route.Provider, now, fable)
	return limitSwitch{session: session, route: route, current: current, target: target}, ok
}

// switchStoppedSessions pins each waiting session on a named account, its own
// or its project's, to another account of the same proxy with room, once per
// stop. A session on the proxy's own pick is left to the proxy, and its config
// root never changes.
func (d *Daemon) switchStoppedSessions(now time.Time) {
	stops, err := d.Registry.LimitResumes()
	if err != nil {
		d.log.Printf("read usage-limit stops: %s", err)
		return
	}
	var view *proxyView
	for _, stop := range stops {
		if stop.State != registry.LimitResumeWaiting || stop.Attempts > 0 || !stop.ResetsAt.IsZero() && stop.ResetsAt.Sub(now) < limitSwitchLead {
			continue
		}
		if view == nil {
			read := d.readProxyView(now)
			view = &read
		}
		target, ok := d.limitSwitchTarget(*view, stop.SessionID, now)
		if !ok || target.current.Pin == nil || target.session.RuntimeKind != surface.RuntimeClaudeHost {
			continue
		}
		d.switchLimitedSession(stop, target.target, now)
	}
}

// switchLimitedSession runs in the background so a slow proxy holds up no
// other stop. A switch that fails counts as the stop's attempt.
func (d *Daemon) switchLimitedSession(stop registry.LimitResume, target proxyacct.Account, now time.Time) {
	claimed, _ := d.claimLimitSwitch(stop.SessionID, stop.TurnID)
	if !claimed {
		return
	}
	d.log.Printf("switch %s to %s: its usage limit stopped it and that account has room", d.resolveDisplay(stop.SessionID), target.Label)
	started := d.background.start(func(ctx context.Context) {
		defer d.unclaimLimitSwitch(stop.SessionID)
		if _, err := d.switchStoppedSession(ctx, stop.SessionID, target.ID); err != nil {
			d.log.Printf("switch %s after its usage limit: %s", d.resolveDisplay(stop.SessionID), err)
			if _, err := d.Registry.CountLimitAttempt(stop.SessionID, stop.TurnID, now); err != nil {
				d.log.Printf("count the switch of %s: %s", d.resolveDisplay(stop.SessionID), err)
			}
			d.limitStopChanged(stop.SessionID)
		}
	})
	if !started {
		d.unclaimLimitSwitch(stop.SessionID)
	}
}

func (d *Daemon) switchStoppedSession(ctx context.Context, sessionID, account string) (actionResult, error) {
	session, err := d.Registry.Session(sessionID)
	if err != nil {
		return actionResult{}, actionFailed(http.StatusNotFound, "not_found", "session not found")
	}
	result, err := d.doSessionAccount(ctx, session, account)
	if err != nil {
		return result, err
	}
	d.releaseMovedLimitStop(sessionID)
	return result, nil
}

// doLimitSwitch is the usage-limit card's switch: to the offered account, or
// the one named.
func (d *Daemon) doLimitSwitch(ctx context.Context, sessionID, account string) (actionResult, error) {
	claimed, switching := d.claimLimitSwitch(sessionID, "")
	if switching {
		return actionResult{}, actionFailed(http.StatusConflict, "switch_busy", "this session is already switching to another account")
	}
	if !claimed {
		return actionResult{}, actionFailed(http.StatusConflict, "switch_refused", "this session is not waiting on a usage limit")
	}
	defer d.unclaimLimitSwitch(sessionID)
	if account == "" {
		now := time.Now()
		if offer := d.cachedLimitSwitchOffers(d.readProxyView(now), now)[sessionID]; offer != nil {
			account = offer.Account
		}
	}
	if account == "" {
		return actionResult{}, actionFailed(http.StatusConflict, "switch_refused", "no other account of this session's proxy has room for it now")
	}
	if account == "auto" {
		return actionResult{}, invalidRequest(fmt.Sprintf("a usage-limit switch names an account, not %q", account))
	}
	return d.switchStoppedSession(context.WithoutCancel(ctx), sessionID, account)
}
