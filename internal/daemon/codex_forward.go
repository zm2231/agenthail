package daemon

import (
	"context"
	"encoding/json"
	"net/http"
	"os"
	"sync"
	"time"

	"github.com/zm2231/agenthail/internal/codexforward"
	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/codexsurface"
)

type codexDesktopForward struct {
	forward *codexforward.Forward
	env     *codexforward.EnvKeeper
}

func (d *Daemon) serveCodexDesktopForward(ctx context.Context) {
	codex, ok := d.adapters().ForSurface(surface.KindCodex).(*codexsurface.Codex)
	if !ok || !codex.ServesDesktopForward() {
		return
	}
	home := codex.Home()
	forward := codexforward.New(home.DesktopForwardState(), home.ControlSocket(), codex.EnsureRuntime, d.log.Printf)
	env := codexforward.NewEnvKeeper(forward, codexforward.NewDesktopEnv(), codex.DesktopCanShare, time.Minute, d.log.Printf)
	codex.SetDesktopConnections(forward.Active)
	d.codexForward.Store(&codexDesktopForward{forward: forward, env: env})
	var loops sync.WaitGroup
	defer loops.Wait()
	loops.Go(func() { env.Run(ctx) })
	if userHome, err := os.UserHomeDir(); err == nil {
		hand := codexforward.NewHandForwarder(userHome, home.State)
		loops.Go(func() {
			codexforward.RetireHandForwarder(ctx, forward, hand, codexsurface.RunningDesktopPID, time.Minute, d.log.Printf)
		})
	}
	forward.Run(ctx)
}

func (d *Daemon) localCodexDesktopForwardHandler(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet {
		http.Error(w, "GET only", http.StatusMethodNotAllowed)
		return
	}
	var result daemonapi.CodexDesktopForward
	if served := d.codexForward.Load(); served != nil {
		forward, env := served.forward.Status(), served.env.Status()
		result.Forward, result.Env = &forward, &env
	}
	w.Header().Set("Content-Type", "application/json")
	_ = json.NewEncoder(w).Encode(result)
}
