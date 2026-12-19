package cli

import (
	"context"
	"encoding/json"
	"net/http"
	"time"

	"github.com/zm2231/agenthail/internal/codexforward"
	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/codexsurface"
)

// attachCodexForward reads the daemon's Codex Desktop forward and hands its
// live Desktop connections to this process's Codex adapter, the only way to
// see a shared Desktop that has no debugging port.
func (a *App) attachCodexForward(codex surface.Surface) *daemonapi.CodexDesktopForward {
	adapter, ok := codex.(*codexsurface.Codex)
	if !ok || !adapter.ServesDesktopForward() {
		return nil
	}
	client, err := a.localDaemonAPI()
	if err != nil {
		return nil
	}
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	body, _, err := client.call(ctx, http.MethodGet, daemonapi.CodexDesktopForwardPath, nil, nil, nil)
	if err != nil {
		return nil
	}
	var forward daemonapi.CodexDesktopForward
	if json.Unmarshal(body, &forward) != nil || forward.Forward == nil {
		return nil
	}
	connections := forward.Forward.DesktopConnections
	adapter.SetDesktopConnections(func() int { return connections })
	return &forward
}

// codexShareNotes says why a running Codex Desktop is not on the shared
// app-server, or why new launches will not be.
func codexShareNotes(status surface.RuntimeStatus, forward *daemonapi.CodexDesktopForward, desktopRunning bool) []surface.RuntimeNote {
	if forward == nil || forward.Forward == nil || status.AppServer != nil && (status.AppServer.Mode == surface.AppServerShared || status.AppServer.Mode == surface.AppServerStranded) {
		return nil
	}
	envSet := forward.Env != nil && forward.Env.Set
	why := ""
	switch {
	case forward.Env != nil && forward.Env.Problem != "":
		why = forward.Env.Problem
	case !forward.Forward.Serving:
		why = "Agenthail's forward to Codex's app-server is not serving: " + forward.Forward.Problem
	default:
		why = "Agenthail has not set the shared address yet"
	}
	if !desktopRunning {
		if envSet {
			return nil
		}
		return []surface.RuntimeNote{{Message: "New Codex Desktop launches will run their own app-server: " + why}}
	}
	reopen := "quit Codex and open it again"
	switch {
	case forward.Forward.DesktopConnections == 0 && forward.Forward.LastRefusal == codexforward.RefusedSecret:
		return []surface.RuntimeNote{{Message: "Codex Desktop is running but cannot connect through Agenthail's forward: it holds an address from before the forward's secret changed", Remediation: reopen}}
	case envSet:
		return []surface.RuntimeNote{{Message: "Codex Desktop runs its own app-server though the shared one is available: it was opened before Agenthail set the shared address, or from a shell that cleared it", Remediation: reopen}}
	default:
		return []surface.RuntimeNote{{Message: "Codex Desktop runs its own app-server, and the shared one is unavailable: " + why}}
	}
}
