package daemon

import (
	"context"
	"errors"
	"fmt"
	"net"
	"net/http"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/zm2231/agenthail/internal/dashconfig"
	"github.com/zm2231/agenthail/internal/httpdrain"
	"github.com/zm2231/agenthail/internal/httpgzip"
	"github.com/zm2231/agenthail/internal/uiconf"
	"github.com/zm2231/agenthail/internal/voice"
)

type dashboardServer struct {
	server        *httpdrain.Server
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
	restored   bool
	rereadOwed bool
	timed      atomic.Bool
	builds     dashboardBuilds
	voice      *voice.Service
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

func newDashboardServer(listen, token string) *dashboardServer {
	ctx, cancel := context.WithCancelCause(context.Background())
	return &dashboardServer{listen: listen, token: token, ctx: ctx, cancel: cancel}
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

// SetDashboardListener hands the dashboard a listener already bound to its
// configured address, for tests and the iOS live harness, which must hold the
// port from the moment they choose it until the daemon serves it. Without one
// the dashboard binds the configured address itself.
func (d *Daemon) SetDashboardListener(listener net.Listener) {
	d.dashboardListener = listener
}

func (d *Daemon) startDashboard() (*dashboardServer, error) {
	handed := d.dashboardListener
	d.dashboardListener = nil
	dashboard, err := d.openDashboard(handed)
	if handed != nil {
		if err == nil && dashboard == nil {
			err = errors.New("a dashboard listener was handed in, but the dashboard is disabled")
		}
		if err != nil {
			handed.Close()
		}
	}
	return dashboard, err
}

func (d *Daemon) openDashboard(handed net.Listener) (*dashboardServer, error) {
	config, err := dashconfig.Load()
	if err != nil || !config.Enabled {
		return nil, err
	}
	token, err := dashconfig.Token()
	if err != nil {
		return nil, err
	}
	listener := handed
	if listener == nil {
		if listener, err = net.Listen("tcp", config.Listen); err != nil {
			return nil, fmt.Errorf("listen dashboard on %s: %w", config.Listen, err)
		}
	} else if !boundTo(listener, config.Listen) {
		return nil, fmt.Errorf("the dashboard listener handed in is bound to %s, not the configured %s", listener.Addr(), config.Listen)
	}
	dashboard := newDashboardServer(config.Listen, token)
	d.restoreViews(dashboard)
	dashboard.server = httpdrain.New(&http.Server{
		Handler:           d.dashboardHandler(dashboard),
		ReadHeaderTimeout: 5 * time.Second,
		IdleTimeout:       60 * time.Second,
		MaxHeaderBytes:    32 << 10,
		BaseContext:       func(net.Listener) context.Context { return dashboard.ctx },
	})
	d.attachMCPCredentials(listener.Addr().String())
	go func() {
		if serveErr := dashboard.server.Serve(listener); serveErr != nil && serveErr != http.ErrServerClosed {
			d.log.Printf("dashboard server: %s", serveErr)
		}
	}()
	d.log.Printf("dashboard enabled on http://%s", config.Listen)
	return dashboard, nil
}

func boundTo(listener net.Listener, address string) bool {
	bound, ok := listener.Addr().(*net.TCPAddr)
	want, err := net.ResolveTCPAddr("tcp", address)
	return ok && err == nil && bound.Port == want.Port && bound.IP.Equal(want.IP)
}

func (d *dashboardServer) shutdown(grace time.Duration) []httpdrain.Held {
	end := time.Now().Add(grace)
	held := d.server.Close(errDaemonStopping, max(0, grace-2*stopSettle))
	began, ended := time.Now(), make(chan struct{})
	go func() {
		defer close(ended)
		d.stopWork()
	}()
	select {
	case <-ended:
	case <-time.After(min(httpdrain.ReadGrace, time.Until(end))):
		held = append(held, httpdrain.Held{Name: "a view build", Took: time.Since(began), Cut: true})
	}
	return held
}

func (d *dashboardServer) stopWork() {
	if d.cancel != nil {
		d.cancel(errDaemonStopping)
	}
	d.builds.stop()
	d.work.stop()
	if d.voice != nil {
		d.voice.Close()
	}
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
	return d.dashboardHeaders(accessPathGuard(compressAPI(mux)))
}

func compressAPI(next http.Handler) http.Handler {
	compressed := httpgzip.Responses(next)
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if strings.HasPrefix(r.URL.Path, "/api/") {
			compressed.ServeHTTP(w, r)
			return
		}
		next.ServeHTTP(w, r)
	})
}
