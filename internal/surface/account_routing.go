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

// AccountRoutes answers for a Codex thread that exists, by its id, and for
// one about to start, by its start options.
type AccountRoutes struct {
	Session func(sessionID string) string
	Start   func(options SessionStartOptions) string
	// Launch decides how a Claude process the adapter is about to start
	// reaches its models, and records it, before the prefix it answers is
	// worked out against that same route.
	Launch func(ctx context.Context, request ClaudeLaunchRequest) ClaudeLaunch
}

type ClaudeLaunchRequest struct {
	SessionID string
	ConfigDir string
	Cwd       string
	Start     bool
}

type ClaudeLaunch struct {
	Env         map[string]string
	ModelPrefix string
}

func (a *AccountRouting) RouteAccounts(routes AccountRoutes) {
	a.mu.Lock()
	defer a.mu.Unlock()
	a.routes = routes
}

func (a *AccountRouting) ModelPrefix(sessionID string) string {
	a.mu.Lock()
	route := a.routes.Session
	a.mu.Unlock()
	if route == nil {
		return ""
	}
	return route(sessionID)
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

func (a *AccountRouting) Launch(ctx context.Context, request ClaudeLaunchRequest) ClaudeLaunch {
	a.mu.Lock()
	route := a.routes.Launch
	a.mu.Unlock()
	if route == nil {
		return ClaudeLaunch{}
	}
	return route(ctx, request)
}

// AccountSwitcher moves a session's requests from the account prefix from
// names to the one ModelPrefix answers now, to, from its next request; ""
// is the proxy's own pick.
type AccountSwitcher interface {
	SwitchAccount(ctx context.Context, sess *Session, from, to string) error
}
