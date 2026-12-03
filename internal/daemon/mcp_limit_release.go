package daemon

import (
	"context"
	"os"
	"slices"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/proxyacct"
	"github.com/zm2231/agenthail/internal/surface"
)

type mcpLimitReleaseInput struct {
	mcpWrite
	Proxy string `json:"proxy" jsonschema:"A configured Claude account proxy, by name."`
}

func (d *Daemon) mcpLimitRelease(_ context.Context, caller *mcpCaller, input mcpLimitReleaseInput) (any, error) {
	const tool = "agenthail_limit_release"
	refused := func(refusal *mcpRefusal) (any, error) {
		d.recordMCPWrite(caller, tool, "", input.ClientRequestID, refusal)
		refusal.audited = true
		return nil, refusal
	}
	if !caller.has("control.all") {
		return refused(refuse("forbidden", tool+" needs control.all."))
	}
	proxy := strings.TrimSpace(input.Proxy)
	home, err := os.UserHomeDir()
	if err != nil {
		return nil, err
	}
	configs, err := surface.ConfiguredProxies(home)
	if err != nil {
		return nil, err
	}
	if !slices.ContainsFunc(configs, func(config proxyacct.Config) bool { return config.Name == proxy }) {
		return refused(refuse("not_found", "no Claude account proxy named "+proxy+" is configured on this computer."))
	}
	released, err := d.releaseProxyLimitStops(proxy, time.Now())
	d.recordMCPWrite(caller, tool, "proxy:"+proxy, input.ClientRequestID, nil)
	if err != nil {
		return nil, err
	}
	return map[string]any{"released": released}, nil
}
