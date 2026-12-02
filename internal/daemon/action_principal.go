package daemon

import (
	"context"
	"fmt"
	"net/http"
	"strings"

	"github.com/zm2231/agenthail/internal/daemonapi"
)

type principalKind string

const (
	principalPerson  principalKind = "person"
	principalDevice  principalKind = "device"
	principalHost    principalKind = "host"
	principalSession principalKind = "session"
)

func sessionPrincipal(sessionID string) principal {
	return principal{ID: "session:" + sessionID, Kind: principalSession, Claimed: sessionID}
}

const localDashboardPrincipal = "local-dashboard"

type principal struct {
	ID              string
	Kind            principalKind
	HostID          string
	HostName        string
	Claimed         string
	DashboardBearer bool
	DashboardToken  bool
	LocalPerson     bool
	Browser         bool
	Vouched         bool
	// ForPerson is a session that answers for the person: their voice operator.
	ForPerson bool
}

type (
	apiDashboardTokenContextKey struct{}
	localPersonContextKey       struct{}
	browserPersonContextKey     struct{}
	personVouchedContextKey     struct{}
)

func principalFromRequest(r *http.Request) principal {
	ctx := r.Context()
	p := principal{ID: localDashboardPrincipal, Kind: principalPerson, Claimed: claimedActor(r.Header.Get(daemonapi.ActionActorHeader)), DashboardBearer: dashboardBearer(ctx)}
	p.DashboardToken, _ = ctx.Value(apiDashboardTokenContextKey{}).(bool)
	p.DashboardToken = p.DashboardToken || p.DashboardBearer
	p.LocalPerson, _ = ctx.Value(localPersonContextKey{}).(bool)
	p.Browser, _ = ctx.Value(browserPersonContextKey{}).(bool)
	if id, ok := ctx.Value(actionPrincipalContextKey{}).(string); ok && id != "" {
		p.ID = id
	}
	if host, ok := ctx.Value(apiHostPrincipalContextKey{}).(apiHostPrincipal); ok {
		p.Kind, p.HostID, p.HostName = principalDevice, host.hostID, host.hostName
		if host.host {
			p.Kind = principalHost
			p.Vouched, _ = ctx.Value(personVouchedContextKey{}).(bool)
			p.Vouched = p.Vouched || r.Header.Get(daemonapi.PersonHeader) == "1"
		}
	}
	return p
}

// A host paired again replays its held actions under a new device token, so a
// host token that names no host cannot own a receipt.
func (p principal) receiptOwner() (string, bool) {
	if p.Kind != principalHost {
		return p.ID, true
	}
	return "host:" + p.HostID, p.HostID != ""
}

// A paired host forwards a session's action under the actor "session <id>".
func (p principal) forThePerson() bool {
	switch p.Kind {
	case principalSession:
		return false
	case principalHost:
		return !strings.HasPrefix(p.Claimed, "session ")
	}
	return true
}

// isThePerson reports whether the person made the request, not merely
// something that reaches the daemon with their reach. The dashboard token is
// readable by every process the person runs, agents included, so it never
// proves the person; a paired host proves it only by vouching that its own
// caller did.
func (p principal) isThePerson() bool {
	switch p.Kind {
	case principalDevice:
		return true
	case principalHost:
		return p.Vouched && p.forThePerson()
	case principalPerson:
		return !p.DashboardToken && (p.LocalPerson || p.Browser)
	}
	return false
}

// A claimed actor is trusted only from a paired host or the dashboard token.
func (p principal) actor() string {
	if p.Kind == principalSession {
		return "session " + p.Claimed
	}
	if p.Kind != principalPerson && strings.TrimSpace(p.HostName) != "" {
		if p.Kind == principalDevice {
			return fmt.Sprintf("device %s", p.HostName)
		}
		if p.Claimed != "" {
			return fmt.Sprintf("%s via host %s", p.Claimed, p.HostName)
		}
		return fmt.Sprintf("host %s", p.HostName)
	}
	if p.LocalPerson {
		return personAppActor
	}
	if p.Claimed == daemonapi.CLIActor && p.DashboardBearer {
		return daemonapi.CLIActor
	}
	return "the dashboard"
}

func (p principal) context(ctx context.Context) context.Context {
	if p.ID != "" && p.ID != localDashboardPrincipal {
		ctx = context.WithValue(ctx, actionPrincipalContextKey{}, p.ID)
	}
	if p.Kind == principalHost || p.Kind == principalDevice {
		ctx = context.WithValue(ctx, apiHostPrincipalContextKey{}, apiHostPrincipal{host: p.Kind == principalHost, hostID: p.HostID, hostName: p.HostName})
	}
	if p.DashboardBearer {
		ctx = context.WithValue(ctx, apiDashboardBearerContextKey{}, true)
	}
	if p.DashboardToken {
		ctx = context.WithValue(ctx, apiDashboardTokenContextKey{}, true)
	}
	if p.LocalPerson {
		ctx = context.WithValue(ctx, localPersonContextKey{}, true)
	}
	if p.Browser {
		ctx = context.WithValue(ctx, browserPersonContextKey{}, true)
	}
	if p.Vouched {
		ctx = context.WithValue(ctx, personVouchedContextKey{}, true)
	}
	return ctx
}
