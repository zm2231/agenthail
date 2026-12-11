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
	prefix func(sessionID string) string
}

func (a *AccountRouting) RouteAccounts(prefix func(sessionID string) string) {
	a.mu.Lock()
	defer a.mu.Unlock()
	a.prefix = prefix
}

func (a *AccountRouting) ModelPrefix(sessionID string) string {
	a.mu.Lock()
	prefix := a.prefix
	a.mu.Unlock()
	if prefix == nil {
		return ""
	}
	return prefix(sessionID)
}

// AccountSwitcher moves a session's requests from the account prefix from
// names to the one ModelPrefix answers now, to, from its next request; ""
// is the proxy's own pick.
type AccountSwitcher interface {
	SwitchAccount(ctx context.Context, sess *Session, from, to string) error
}
