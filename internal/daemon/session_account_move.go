package daemon

import (
	"context"
	"os"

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
	_ = d.Registry.RecordHistory(registry.AccountLeftBehind(sessionID, pin, why))
}

func (d *Daemon) claudeRootRouteNamed(choice string) accountRoute {
	home, err := os.UserHomeDir()
	if err == nil {
		var path string
		if path, err = surface.ResolveClaudeConfigRoot(home, choice); err == nil {
			return d.claudeRootRoute(path)
		}
	}
	return accountRoute{Provider: "claude", Why: "its Claude config directory is not known here: " + err.Error()}
}

// finishRootMove marks a session's move to another config root done,
// recording it in the session's history and forgetting its pin to a proxy
// that root does not run through, all in one commit.
func (d *Daemon) finishRootMove(moveID, sessionID, root string, route accountRoute, detail string) error {
	proxy := ""
	if route.routed() {
		proxy = route.Proxy.Name
	}
	if _, err := d.Registry.CompleteRootMove(moveID, sessionID, root, detail, proxy, registry.MovePreparing); err != nil {
		return err
	}
	d.publishMove(sessionID)
	return nil
}
