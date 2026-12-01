package daemon

import (
	"context"
	"errors"
	"fmt"
	"net"
	"net/http"
	"sync"
	"sync/atomic"
	"time"

	"github.com/zm2231/agenthail/internal/dashconfig"
	"github.com/zm2231/agenthail/internal/uiconf"
	"github.com/zm2231/agenthail/internal/voice"
)

type dashboardServer struct {
	server        *http.Server
	cancel        context.CancelCauseFunc
	listen        string
	token         string
	devices       browserDevices
	stateMu       sync.Mutex
	stateAt       time.Time
	stateVersion  atomic.Uint64
	cachedVersion uint64
	state         dashboardState
	// restored is set while state is the overview saved before a restart.
	restored bool
	builds   dashboardBuilds
	voice    *voice.Service
	// ctx ends when the dashboard shuts down; work started with goWork
	// runs under it, and shutdown waits for it.
	ctx  context.Context
	work workGroup
}

// workGroup counts the goroutines stop waits for. Once stop begins it starts
// no more, so every start is ordered before stop's wait.
type workGroup struct {
	mu      sync.Mutex
	stopped bool
	running sync.WaitGroup
}

func (g *workGroup) start() bool {
	g.mu.Lock()
	defer g.mu.Unlock()
	if g.stopped {
		return false
	}
	g.running.Add(1)
	return true
}

func (g *workGroup) done() {
	g.running.Done()
}

func (g *workGroup) stop() {
	g.mu.Lock()
	g.stopped = true
	g.mu.Unlock()
	g.running.Wait()
}

func (d *dashboardServer) lifetime() context.Context {
	if d.ctx == nil {
		return context.Background()
	}
	return d.ctx
}

// goWork runs work under the dashboard's lifetime, and reports false when
// the dashboard has already shut down and the work will not run.
func (d *dashboardServer) goWork(work func(context.Context)) bool {
	if !d.work.start() {
		return false
	}
	ctx := d.lifetime()
	go func() {
		defer d.work.done()
		work(ctx)
	}()
	return true
}

func (d *dashboardServer) invalidate() {
	d.stateVersion.Add(1)
}

func (d *Daemon) invalidateDashboard() {
	if dashboard := d.dashboard.Load(); dashboard != nil {
		dashboard.invalidate()
	}
}

func (d *Daemon) startDashboard() (*dashboardServer, error) {
	config, err := dashconfig.Load()
	if err != nil || !config.Enabled {
		return nil, err
	}
	token, err := dashconfig.Token()
	if err != nil {
		return nil, err
	}
	listener, err := net.Listen("tcp", config.Listen)
	if err != nil {
		return nil, fmt.Errorf("listen dashboard on %s: %w", config.Listen, err)
	}
	serverCtx, cancel := context.WithCancelCause(context.Background())
	dashboard := &dashboardServer{listen: config.Listen, token: token, cancel: cancel, ctx: serverCtx}
	d.restoreViews(dashboard)
	dashboard.server = &http.Server{
		Handler:           d.dashboardHandler(dashboard),
		ReadHeaderTimeout: 5 * time.Second,
		IdleTimeout:       60 * time.Second,
		MaxHeaderBytes:    32 << 10,
		BaseContext:       func(net.Listener) context.Context { return serverCtx },
	}
	d.attachMCPCredentials(listener.Addr().String())
	go func() {
		if serveErr := dashboard.server.Serve(listener); serveErr != nil && serveErr != http.ErrServerClosed {
			d.log.Printf("dashboard server: %s", serveErr)
		}
	}()
	d.log.Printf("dashboard enabled on http://%s", config.Listen)
	return dashboard, nil
}

const dashboardShutdownTimeout = 5 * time.Second

func (d *dashboardServer) shutdown() error {
	if d.cancel != nil {
		d.cancel(errDaemonStopping)
	}
	ctx, cancel := context.WithTimeout(context.Background(), dashboardShutdownTimeout)
	defer cancel()
	err := d.server.Shutdown(ctx)
	if errors.Is(err, context.DeadlineExceeded) {
		err = d.server.Close()
	}
	d.builds.stop()
	d.work.stop()
	if d.voice != nil {
		d.voice.Close()
	}
	return err
}

func (d *Daemon) dashboardHandler(dashboard *dashboardServer) http.Handler {
	d.dashboard.Store(dashboard)
	if _, err := webPushKey(); err != nil {
		d.log.Printf("dashboard: %s", err)
	}
	dashboard.devices = d.Registry
	mux := http.NewServeMux()
	mux.HandleFunc("/", dashboard.page)
	mux.Handle("/js/", dashboardModuleHandler())
	mux.Handle("/css/", dashboardStylesHandler())
	mux.HandleFunc("/tokens.css", dashboard.asset("text/css; charset=utf-8", dashboardCSS))
	mux.HandleFunc("/palette.css", dashboard.asset("text/css; charset=utf-8", []byte(uiconf.PaletteCSS())))
	mux.HandleFunc("/logo.png", dashboard.asset("image/png", dashboardLogo))
	mux.HandleFunc("/favicon.png", dashboard.asset("image/png", dashboardFavicon))
	mux.HandleFunc("/favicon.ico", dashboard.asset("image/png", dashboardFavicon))
	mux.HandleFunc("/api/state", dashboard.guard(func(w http.ResponseWriter, r *http.Request) { d.dashboardStateCached(dashboard, w, r) }))
	mux.HandleFunc("/api/session", dashboard.guard(d.hostRouted("id", d.dashboardSessionHandler)))
	mux.HandleFunc("/api/session-metadata", dashboard.guard(d.hostRouted("id", d.dashboardSessionMetadataHandler)))
	mux.HandleFunc("/api/session-attachment", dashboard.guard(d.hostRouted("sessionId", d.apiSessionAttachmentHandler)))
	mux.HandleFunc("/api/session-stream", dashboard.guard(d.hostRouted("id", d.apiSessionStreamHandler)))
	mux.HandleFunc("/api/models", dashboard.guard(d.hostRouted("id", d.dashboardModelsHandler)))
	mux.HandleFunc("/api/requests", dashboard.guard(d.hostRouted("sessionId", d.requestsHandler)))
	mux.HandleFunc("/api/search", dashboard.guard(d.dashboardSearchHandler))
	mux.HandleFunc("/api/history", dashboard.guard(d.hostRouted("sessionId", d.dashboardHistoryHandler)))
	mux.HandleFunc("/api/action", dashboard.guard(d.actionsHTTPHandler(actionFormatDashboard)))
	mux.HandleFunc("/api/settings", dashboard.guard(d.dashboardSettingsHandler))
	mux.HandleFunc("/api/claude/compact-settings", dashboard.guard(d.claudeCompactSettingsHandler))
	mux.HandleFunc("/api/settings/remote-qr", dashboard.guard(d.dashboardRemoteQRHandler))
	d.registerAPIV1(mux, dashboard)
	mux.Handle("/mcp", d.mcpHandler())
	mux.Handle(extensionFetchPath, d.extensionFetchHandler())
	mux.Handle(extensionBadgePath, d.extensionBadgeHandler())
	return d.dashboardHeaders(accessPathGuard(mux))
}
