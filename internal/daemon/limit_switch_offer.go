package daemon

import (
	"sync"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
)

const limitSwitchOfferTTL = 5 * time.Second

type limitSwitchOffer struct {
	Account string `json:"account"`
	Label   string `json:"label"`
	Reason  string `json:"reason"`
}

type limitOffers struct {
	mu     sync.Mutex
	offers map[string]*limitSwitchOffer
	readAt time.Time
	fresh  bool
}

func newLimitOffers() *limitOffers {
	return &limitOffers{}
}

func (m *limitOffers) forget() {
	m.mu.Lock()
	m.fresh = false
	m.mu.Unlock()
}

func (d *Daemon) cachedLimitSwitchOffers(view proxyView, now time.Time) map[string]*limitSwitchOffer {
	moves := d.limitStops.offers
	moves.mu.Lock()
	if moves.fresh && now.Sub(moves.readAt) < limitSwitchOfferTTL {
		offers := moves.offers
		moves.mu.Unlock()
		return offers
	}
	moves.mu.Unlock()
	stops, err := d.Registry.LimitResumes()
	if err != nil {
		return nil
	}
	offers := d.limitSwitchOffers(view, stops, now)
	moves.mu.Lock()
	moves.offers, moves.readAt, moves.fresh = offers, now, true
	moves.mu.Unlock()
	return offers
}

func (d *Daemon) limitSwitchOffers(view proxyView, stops []registry.LimitResume, now time.Time) map[string]*limitSwitchOffer {
	offers := map[string]*limitSwitchOffer{}
	for _, stop := range stops {
		if stop.State != registry.LimitResumeWaiting {
			continue
		}
		if target, ok := d.limitSwitchTarget(view, stop.SessionID, now); ok {
			offers[stop.SessionID] = &limitSwitchOffer{Account: target.target.ID, Label: target.target.Label, Reason: "it has room on the " + target.route.Proxy.Name + " proxy"}
		}
	}
	return offers
}

func sameLimitSwitchOffer(a, b *limitSwitchOffer) bool {
	if a == nil || b == nil {
		return a == b
	}
	return *a == *b
}
