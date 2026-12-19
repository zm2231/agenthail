package daemon

import (
	"context"
	"fmt"
	"net"
	"net/http"
	"net/url"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

type mcpClaudePoolInput struct {
	mcpWrite
	Proxy string `json:"proxy,omitempty" jsonschema:"A configured Claude account proxy, by name; needed with on."`
	On    *bool  `json:"on,omitempty" jsonschema:"Turn the pool on or off; leave out to read it."`
}

const claudePoolExtension = "claude-pool"

func (d *Daemon) mcpClaudePool(ctx context.Context, caller *mcpCaller, input mcpClaudePoolInput) (any, error) {
	if caller.extension != claudePoolExtension || !caller.has("control.all") {
		refusal := refuse("forbidden", "agenthail_claude_pool is for the claude-pool extension with control.all.")
		d.recordMCPWrite(caller, "agenthail_claude_pool", "", input.ClientRequestID, refusal)
		refusal.audited = true
		return nil, refusal
	}
	if input.On == nil {
		pool, err := d.Registry.ClaudePool()
		if err != nil {
			return nil, err
		}
		return d.claudePoolView(pool), nil
	}
	value := "off"
	if *input.On {
		value = "on"
	}
	return d.mcpAction(ctx, caller, "agenthail_claude_pool", input.mcpWrite, dashboardActionRequest{Action: "claude-pool", Proxy: strings.TrimSpace(input.Proxy), Value: value})
}

type claudePoolView struct {
	Proxy     string    `json:"proxy,omitempty"`
	URL       string    `json:"url,omitempty"`
	On        bool      `json:"on"`
	ChangedAt time.Time `json:"changedAt,omitzero"`
	Host      string    `json:"host,omitempty"`
}

func (d *Daemon) claudePoolView(pool *registry.ClaudePool) claudePoolView {
	if pool == nil {
		return claudePoolView{}
	}
	return claudePoolView{Proxy: pool.Proxy, URL: pool.URL, On: pool.On, ChangedAt: pool.ChangedAt.UTC(), Host: d.hostNames()(pool.OriginHost)}
}

// Only the claude-pool extension turns the pool on or off: its MCP calls act
// as its extension sender, which no client or session can claim.
func (d *Daemon) doClaudePool(ctx context.Context, p principal, request dashboardActionRequest) (actionResult, error) {
	if p.Kind != principalSession || p.Claimed != surface.ExtensionSender(claudePoolExtension, "").ID {
		return actionResult{}, actionFailed(http.StatusForbidden, "forbidden", "only the claude-pool extension turns the Claude pool on or off")
	}
	name := strings.TrimSpace(request.Proxy)
	if name == "" {
		return actionResult{}, invalidRequest("proxy is required")
	}
	if request.Value != "on" && request.Value != "off" {
		return actionResult{}, invalidRequest("value is on or off")
	}
	current, err := d.Registry.ClaudePool()
	if err != nil {
		return actionResult{}, err
	}
	var pool registry.ClaudePool
	if request.Value == "off" && current != nil && current.Proxy == name {
		pool = *current
		pool.On = false
	} else if pool, err = d.readClaudePool(ctx, name); err != nil {
		return actionResult{}, err
	} else {
		pool.On = request.Value == "on"
	}
	saved, err := d.Registry.SetClaudePool(pool)
	if err != nil {
		return actionResult{}, actionFailed(http.StatusInternalServerError, "internal_error", err.Error())
	}
	d.claudePoolHealth.forget()
	d.flushCatalog("claude pool")
	return actionOK(map[string]any{"pool": d.claudePoolView(&saved)}), nil
}

// readClaudePool takes the client key from the proxy itself, so the key never
// passes through the caller.
func (d *Daemon) readClaudePool(ctx context.Context, name string) (registry.ClaudePool, error) {
	config, ok := proxyNamed(d.configuredProxies(), name)
	if !ok {
		return registry.ClaudePool{}, actionFailed(http.StatusNotFound, "not_found", "no Claude account proxy named "+name+" is configured on this computer")
	}
	if refuseLoopbackPool && loopbackURL(config.URL) {
		return registry.ClaudePool{}, actionFailed(http.StatusConflict, "proxy_loopback", fmt.Sprintf("the %s proxy's address %s names this computer only, which paired computers cannot reach; configure it by an address they can", name, config.URL))
	}
	keys, ok := d.proxyUsage.Entry(config).Client().(interface {
		ClientKeys(context.Context) ([]string, error)
	})
	if !ok {
		return registry.ClaudePool{}, actionFailed(http.StatusConflict, "proxy_unsupported", fmt.Sprintf("the %s proxy cannot give its client keys", name))
	}
	ctx, cancel := context.WithTimeout(ctx, d.proxyUsage.KeyedTimeout())
	defer cancel()
	list, err := keys.ClientKeys(ctx)
	if err != nil {
		return registry.ClaudePool{}, actionFailed(http.StatusBadGateway, "proxy_unreadable", fmt.Sprintf("read the %s proxy's client keys: %s", name, proxyWriteProblem(config, err)))
	}
	for _, key := range list {
		if key = strings.TrimSpace(key); key != "" && !strings.ContainsAny(key, "\r\n") {
			return registry.ClaudePool{Proxy: name, URL: config.URL, ClientKey: key}, nil
		}
	}
	return registry.ClaudePool{}, actionFailed(http.StatusConflict, "proxy_no_client_key", fmt.Sprintf("the %s proxy takes no client key; add one to its api-keys", name))
}

var refuseLoopbackPool = true

func loopbackURL(raw string) bool {
	parsed, err := url.Parse(raw)
	if err != nil {
		return true
	}
	host := parsed.Hostname()
	if strings.EqualFold(host, "localhost") {
		return true
	}
	ip := net.ParseIP(host)
	return ip != nil && ip.IsLoopback()
}

func (d *Daemon) adoptClaudePool(pool *registry.ClaudePool) error {
	if pool == nil {
		return nil
	}
	changed, err := d.Registry.AdoptClaudePool(*pool)
	if err != nil || !changed {
		return err
	}
	d.claudePoolHealth.forget()
	d.flushCatalog("claude pool")
	return nil
}
