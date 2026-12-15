package daemon

import (
	"context"
	"fmt"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"time"

	"github.com/zm2231/agenthail/internal/proxyacct"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

const (
	claudePoolHealthTTL     = 30 * time.Second
	claudePoolHealthTimeout = 3 * time.Second
)

type claudePoolHealth struct {
	mu     sync.Mutex
	url    string
	err    error
	at     time.Time
	client *http.Client
}

func (h *claudePoolHealth) forget() {
	h.mu.Lock()
	defer h.mu.Unlock()
	h.url, h.err, h.at = "", nil, time.Time{}
}

// check answers from the last probe of the same address for a while, so a
// burst of launches does not wait on the proxy once each.
func (h *claudePoolHealth) check(ctx context.Context, base string, now time.Time) error {
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.url == base && now.Sub(h.at) < claudePoolHealthTTL {
		return h.err
	}
	ctx, cancel := context.WithTimeout(ctx, claudePoolHealthTimeout)
	defer cancel()
	h.url, h.at, h.err = base, now, probeClaudePool(ctx, h.client, base)
	return h.err
}

func probeClaudePool(ctx context.Context, client *http.Client, base string) error {
	if client == nil {
		client = http.DefaultClient
	}
	request, err := http.NewRequestWithContext(ctx, http.MethodGet, strings.TrimRight(base, "/")+"/healthz", nil)
	if err != nil {
		return err
	}
	response, err := client.Do(request)
	if err != nil {
		return err
	}
	response.Body.Close()
	if response.StatusCode != http.StatusOK {
		return fmt.Errorf("its health check answered HTTP %d", response.StatusCode)
	}
	return nil
}

// claudeLaunch is the one place a hosted Claude process's route is decided.
// What it records is what sessionAccountRoute reads afterwards, and the
// prefix it answers is for that same route, so a session is never sent a
// proxy's account prefix while it talks to Anthropic directly.
func (d *Daemon) claudeLaunch(ctx context.Context, request surface.ClaudeLaunchRequest) surface.ClaudeLaunch {
	root := request.ConfigDir
	if root == "" {
		root = d.defaultClaudeRoot()
	}
	route, pool, why := d.poolLaunchRoute(ctx, root)
	launch := registry.SessionLaunch{Why: why, At: time.Now()}
	if pool != nil {
		launch.Proxy = route.Proxy.Name
	}
	if err := d.Registry.RecordSessionLaunch(request.SessionID, launch); err != nil {
		d.log.Printf("record how Claude session %s starts: %s", request.SessionID, err)
	}
	var out surface.ClaudeLaunch
	if pool != nil {
		out.Env = d.claudePoolEnv(*pool, request, d.launchRole(ctx, request))
	} else {
		route = d.claudeRootRoute(root)
	}
	out.ModelPrefix = d.launchModelPrefix(request, route)
	return out
}

func (d *Daemon) defaultClaudeRoot() string {
	home, err := os.UserHomeDir()
	if err != nil {
		return ""
	}
	return filepath.Clean(surface.ClaudeConfigDir(home))
}

// poolLaunchRoute is the pool's route for a process starting in root, or nil
// and why the process signs in on its own instead.
func (d *Daemon) poolLaunchRoute(ctx context.Context, root string) (accountRoute, *registry.ClaudePool, string) {
	pool, err := d.Registry.ClaudePool()
	switch {
	case err != nil:
		return accountRoute{}, nil, "the Claude pool setting could not be read: " + err.Error()
	case pool == nil:
		return accountRoute{}, nil, "no Claude pool is set up"
	case !pool.On:
		return accountRoute{}, nil, "the Claude pool is off"
	}
	if found, ok := surface.ClaudeConfigRootFor(d.currentClaudeConfigRoots(), root); ok && found.Proxy != "" {
		return accountRoute{}, nil, fmt.Sprintf("its Claude config directory already runs through the %s proxy", found.Proxy)
	}
	if base := surface.ClaudeRootSettingsBaseURL(root); base != "" {
		return accountRoute{}, nil, "its Claude config directory's settings send it to " + base
	}
	if err := d.claudePoolHealth.check(ctx, pool.URL, time.Now()); err != nil {
		return accountRoute{}, nil, fmt.Sprintf("the pool's %s proxy at %s did not answer: %s", pool.Proxy, pool.URL, err)
	}
	return accountRoute{Provider: "claude", Proxy: d.poolProxyConfig(*pool)}, pool, ""
}

// poolProxyConfig is this host's own configuration of the pool's proxy when
// it has one, so its name and management key apply; otherwise the pool's
// record, whose management the pool's host answers for.
func (d *Daemon) poolProxyConfig(pool registry.ClaudePool) proxyacct.Config {
	if config, ok := proxyacct.Match(d.configuredProxies(), pool.URL); ok {
		return config
	}
	return proxyacct.Config{Name: pool.Proxy, Kind: "cliproxyapi", URL: pool.URL}
}

// proxyConfigNamed is a proxy this host configures, or the pool's proxy
// under the name the pool gives it.
func (d *Daemon) proxyConfigNamed(name string) (proxyacct.Config, bool) {
	if config, ok := proxyNamed(d.configuredProxies(), name); ok {
		return config, true
	}
	if pool, err := d.Registry.ClaudePool(); err == nil && pool != nil && pool.Proxy == name {
		return d.poolProxyConfig(*pool), true
	}
	return proxyacct.Config{}, false
}

func (d *Daemon) poolRoute(name string) accountRoute {
	route := accountRoute{Provider: "claude"}
	config, ok := d.proxyConfigNamed(name)
	if !ok {
		route.Why = fmt.Sprintf("it started through the %s proxy as the Claude pool, which this host no longer knows", name)
		return route
	}
	route.Proxy = config
	return route
}

// launchedRoute is the pool's route for a session whose process last started
// through it, else the route of the root it runs in.
func (d *Daemon) launchedRoute(sessionID string, root func() accountRoute) accountRoute {
	if launch, found, err := d.Registry.SessionLaunch(sessionID); err == nil && found && launch.Pooled() {
		return d.poolRoute(launch.Proxy)
	}
	return root()
}

func (d *Daemon) claudePoolEnv(pool registry.ClaudePool, request surface.ClaudeLaunchRequest, role string) map[string]string {
	headers := []string{"X-Agenthail-Session: " + headerValue(request.SessionID)}
	if project, err := d.sessionProject(surface.Session{Surface: surface.KindClaude, Cwd: request.Cwd}); err == nil && project != nil {
		headers = append(headers, "X-Agenthail-Project: "+headerValue(project.ID))
	}
	headers = append(headers, "X-Agenthail-Role: "+role)
	return map[string]string{
		"ANTHROPIC_BASE_URL":       pool.URL,
		"ANTHROPIC_AUTH_TOKEN":     pool.ClientKey,
		"ANTHROPIC_CUSTOM_HEADERS": strings.Join(headers, "\n"),
	}
}

// Claude Code splits ANTHROPIC_CUSTOM_HEADERS into lines.
func headerValue(value string) string {
	return strings.NewReplacer("\r", "", "\n", "").Replace(value)
}

// launchRole is agent for a session another session started, main for one
// the person or a lead runs.
func (d *Daemon) launchRole(ctx context.Context, request surface.ClaudeLaunchRequest) string {
	if request.Start {
		if source := surface.SourceSessionID(ctx); source != "" && source != surface.PersonSessionID {
			return "agent"
		}
		return "main"
	}
	if origin, found, err := d.Registry.SessionOrigin(request.SessionID); err == nil && found && origin.Via == registry.OriginAgent {
		return "agent"
	}
	return "main"
}

func (d *Daemon) launchModelPrefix(request surface.ClaudeLaunchRequest, route accountRoute) string {
	if !route.routed() {
		return ""
	}
	if !request.Start {
		if session, err := d.Registry.Session(request.SessionID); err == nil {
			choice, err := d.sessionAccount(session, route)
			if err != nil {
				d.log.Printf("read the proxy account of %s: %s", request.SessionID, err)
			}
			return choice.prefix()
		}
	}
	if request.Cwd == "" {
		return ""
	}
	project, err := d.sessionProject(surface.Session{Surface: surface.KindClaude, Cwd: request.Cwd})
	if err != nil || project == nil {
		return ""
	}
	pin, err := d.projectAccount(project.ID, route)
	if err != nil || pin == nil {
		return ""
	}
	return pin.Prefix
}
