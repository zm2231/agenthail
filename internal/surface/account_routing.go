package surface

import (
	"context"
	"sync"
)

// AccountRouting is how an adapter learns which proxy account a session's
// requests go to: the model prefix that proxy serves the account under, ""
// for the proxy's own pick. The daemon decides it; the adapter applies it at
// every open.
type AccountRouting struct {
	mu     sync.Mutex
	routes AccountRoutes
}

// AccountRoutes answers for a conversation that exists, by its id and the
// Claude config directory it opens in ("" for the one it is recorded in),
// and for one about to start, by its start options.
type AccountRoutes struct {
	Session func(sessionID, configDir string) string
	Start   func(options SessionStartOptions) string
}

func (a *AccountRouting) RouteAccounts(routes AccountRoutes) {
	a.mu.Lock()
	defer a.mu.Unlock()
	a.routes = routes
}

func (a *AccountRouting) ModelPrefix(sessionID, configDir string) string {
	a.mu.Lock()
	route := a.routes.Session
	a.mu.Unlock()
	if route == nil {
		return ""
	}
	return route(sessionID, configDir)
}

func (a *AccountRouting) StartModelPrefix(options SessionStartOptions) string {
	a.mu.Lock()
	route := a.routes.Start
	a.mu.Unlock()
	if route == nil {
		return ""
	}
	return route(options)
}

// AccountSwitcher moves a session's requests from the account prefix from
// names to the one ModelPrefix answers now, to, from its next request; ""
// is the proxy's own pick.
type AccountSwitcher interface {
	SwitchAccount(ctx context.Context, sess *Session, from, to string) error
}
