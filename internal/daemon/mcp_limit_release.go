package daemon

import (
	"context"
	"net/http"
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

func (d *Daemon) mcpLimitRelease(ctx context.Context, caller *mcpCaller, input mcpLimitReleaseInput) (any, error) {
	if !caller.has("control.all") {
		refusal := refuse("forbidden", "agenthail_limit_release needs control.all.")
		d.recordMCPWrite(caller, "agenthail_limit_release", "", input.ClientRequestID, refusal)
		refusal.audited = true
		return nil, refusal
	}
	return d.mcpAction(ctx, caller, "agenthail_limit_release", input.mcpWrite, dashboardActionRequest{Action: "limit-release", Proxy: strings.TrimSpace(input.Proxy)})
}

func (d *Daemon) doLimitRelease(_ context.Context, _ principal, request dashboardActionRequest) (actionResult, error) {
	proxy := strings.TrimSpace(request.Proxy)
	if proxy == "" {
		return actionResult{}, invalidRequest("proxy is required")
	}
	home, err := os.UserHomeDir()
	if err != nil {
		return actionResult{}, actionFailed(http.StatusInternalServerError, "internal_error", err.Error())
	}
	configs, err := surface.ConfiguredProxies(home)
	if err != nil {
		return actionResult{}, actionFailed(http.StatusInternalServerError, "internal_error", err.Error())
	}
	if !slices.ContainsFunc(configs, func(config proxyacct.Config) bool { return config.Name == proxy }) {
		return actionResult{}, actionFailed(http.StatusNotFound, "not_found", "no Claude account proxy named "+proxy+" is configured on this computer")
	}
	released, err := d.releaseProxyLimitStops(proxy, time.Now())
	if err != nil {
		return actionResult{}, actionFailed(http.StatusInternalServerError, "internal_error", err.Error())
	}
	return actionOK(map[string]any{"released": released}), nil
}
