package daemon

import (
	"cmp"
	"context"

	"github.com/zm2231/agenthail/internal/proxyacct"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

// moveAccount is a moving session's own account pin, with the URL of its
// proxy, since paired hosts may name one proxy differently.
type moveAccount struct {
	Pin      registry.AccountPin `json:"pin"`
	ProxyURL string              `json:"proxyUrl"`
}

func (d *Daemon) movingAccount(sessionID string) (*moveAccount, error) {
	pin, err := d.Registry.SessionAccount(sessionID)
	if err != nil || pin == nil {
		return nil, err
	}
	config, ok := proxyNamed(d.configuredProxies(), pin.Proxy)
	if !ok {
		return nil, nil
	}
	return &moveAccount{Pin: *pin, ProxyURL: config.URL}, nil
}

// takeMovedAccount keeps a moved session's pin when the session reaches the
// same proxy here, under this host's name for it; otherwise the session is
// left to the proxy's own pick, or its project's default, and the history
// says why.
func (d *Daemon) takeMovedAccount(ctx context.Context, session *surface.Session, moved *moveAccount) {
	if moved == nil {
		return
	}
	route := d.sessionAccountRoute(session)
	here, err := proxyacct.Endpoint(route.Proxy.URL)
	there, thereErr := proxyacct.Endpoint(moved.ProxyURL)
	if !route.routed() || err != nil || thereErr != nil || here != there {
		d.recordAccountLeftBehind(session.ID, moved.Pin, "this host reaches no such proxy from where the session runs")
		return
	}
	pin := moved.Pin
	pin.Proxy = route.Proxy.Name
	before, err := d.sessionAccount(session, route)
	if err != nil {
		d.log.Printf("read the account of moved session %s: %s", session.ID, err)
		return
	}
	if err := d.Registry.SetSessionAccount(session.ID, &pin); err != nil {
		d.log.Printf("keep the account pin of moved session %s: %s", session.ID, err)
		return
	}
	after, err := d.sessionAccount(session, route)
	if err == nil {
		err = d.switchAccount(ctx, session, before.prefix(), after.prefix())
	}
	if err != nil {
		d.log.Printf("apply the account pin of moved session %s: %s", session.ID, err)
	}
}

func (d *Daemon) recordAccountLeftBehind(sessionID string, pin registry.AccountPin, why string) {
	label := cmp.Or(pin.Label, pin.Account, "the proxy's own pick")
	_ = d.Registry.RecordHistory(registry.HistoryEntry{Kind: "session-operation", SessionID: sessionID, Result: "left its account " + label + " on the " + pin.Proxy + " proxy: " + why})
}

// dropUnroutedAccountPin forgets a session's pin to a proxy its config root
// no longer reaches, as after a move to another root.
func (d *Daemon) dropUnroutedAccountPin(sessionID string) {
	session, err := d.Registry.Session(sessionID)
	if err != nil {
		return
	}
	pin, err := d.Registry.SessionAccount(sessionID)
	if err != nil || pin == nil {
		return
	}
	route := d.sessionAccountRoute(session)
	if route.routed() && route.Proxy.Name == pin.Proxy {
		return
	}
	if err := d.Registry.SetSessionAccount(sessionID, nil); err != nil {
		d.log.Printf("forget the account pin of %s: %s", sessionID, err)
		return
	}
	d.recordAccountLeftBehind(sessionID, *pin, "its config directory no longer runs through that proxy")
}
