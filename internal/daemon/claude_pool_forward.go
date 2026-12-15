package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"time"

	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/proxyacct"
	"github.com/zm2231/agenthail/internal/registry"
)

const claudePoolAccountsPath = "/api/v1/claude-pool/accounts"

const claudePoolForwardTimeout = 30 * time.Second

func (d *Daemon) launchedPoolProxy(sessionID string) string {
	launch, found, err := d.Registry.SessionLaunch(sessionID)
	if err != nil || !found {
		return ""
	}
	return launch.Proxy
}

// poolForward is the pool when route is its proxy and this host holds no
// management key for it: the pool's own host reads and pins its accounts.
func (d *Daemon) poolForward(route accountRoute) (*registry.ClaudePool, bool) {
	if !route.routed() || route.Proxy.Management != nil {
		return nil, false
	}
	pool, err := d.Registry.ClaudePool()
	if err != nil || pool == nil || pool.OriginHost == d.hostIdentity().ID {
		return nil, false
	}
	here, err := proxyacct.Endpoint(route.Proxy.URL)
	there, thereErr := proxyacct.Endpoint(pool.URL)
	if err != nil || thereErr != nil || here != there {
		return nil, false
	}
	return pool, true
}

type claudePoolAccounts struct {
	Options []accountOption      `json:"options"`
	Problem *accountsProblem     `json:"problem,omitempty"`
	Pin     *registry.AccountPin `json:"pin,omitempty"`
}

func (d *Daemon) poolHolderOptions(ctx context.Context, pool *registry.ClaudePool, route accountRoute, fable bool) ([]accountOption, *accountsProblem) {
	var answer claudePoolAccounts
	query := url.Values{}
	if fable {
		query.Set("fable", "1")
	}
	if err := d.poolHolderCall(ctx, pool, http.MethodGet, query, nil, &answer); err != nil {
		return []accountOption{}, &accountsProblem{Problem: string(proxyacct.Unreachable), Message: fmt.Sprintf("The %s proxy's accounts are read on %s, which did not answer: %s", route.Proxy.Name, d.hostNames()(pool.OriginHost), err)}
	}
	if answer.Options == nil {
		answer.Options = []accountOption{}
	}
	return answer.Options, answer.Problem
}

func (d *Daemon) poolHolderPin(ctx context.Context, pool *registry.ClaudePool, route accountRoute, accountID string) (*registry.AccountPin, error) {
	body, err := json.Marshal(map[string]string{"account": accountID})
	if err != nil {
		return nil, err
	}
	var answer claudePoolAccounts
	if err := d.poolHolderCall(ctx, pool, http.MethodPost, url.Values{}, body, &answer); err != nil {
		var status hosts.StatusError
		if errors.As(err, &status) && status.Code != "" {
			return nil, actionFailed(status.Status, status.Code, status.Message)
		}
		return nil, actionFailed(http.StatusBadGateway, "proxy_unreadable", fmt.Sprintf("the %s proxy's accounts are pinned on %s, which did not answer: %s", route.Proxy.Name, d.hostNames()(pool.OriginHost), err))
	}
	if answer.Pin == nil {
		return nil, actionFailed(http.StatusBadGateway, "proxy_unreadable", fmt.Sprintf("%s gave no pin for %s", d.hostNames()(pool.OriginHost), accountID))
	}
	pin := *answer.Pin
	pin.Proxy = route.Proxy.Name
	return &pin, nil
}

// poolHolderCall asks the pool's host directly, or, when this host is not
// paired with it, through a paired host that is.
func (d *Daemon) poolHolderCall(ctx context.Context, pool *registry.ClaudePool, method string, query url.Values, body []byte, out any) error {
	ctx, cancel := context.WithTimeout(ctx, claudePoolForwardTimeout)
	defer cancel()
	var targets []*pairedHost
	if holder, ok := d.pairedHost(pool.OriginHost); ok {
		targets = append(targets, holder)
	} else {
		for _, host := range d.pairedHosts() {
			if state, _ := host.status(); state == hostStateConnected {
				targets = append(targets, host)
			}
		}
	}
	if len(targets) == 0 {
		return fmt.Errorf("no paired host reaches %s", d.hostNames()(pool.OriginHost))
	}
	header := http.Header{}
	if body != nil {
		header.Set("Content-Type", "application/json")
	}
	var last error
	for _, host := range targets {
		response, err := host.client.Do(ctx, method, claudePoolAccountsPath, query, body, header)
		if err == nil {
			var answer []byte
			if answer, err = hosts.ReadResponse(response); err == nil {
				return json.Unmarshal(answer, out)
			}
		}
		var status hosts.StatusError
		if errors.As(err, &status) && status.Status != http.StatusServiceUnavailable && status.Status != http.StatusConflict {
			return err
		}
		last = err
	}
	return last
}

// claudePoolAccountsHandler answers a paired host for the pool's proxy: its
// accounts, or a pin to one. A host without the proxy's key passes the
// request on to the pool's host once.
func (d *Daemon) claudePoolAccountsHandler(w http.ResponseWriter, r *http.Request) {
	pool, err := d.Registry.ClaudePool()
	if err != nil {
		writeAPIError(w, http.StatusInternalServerError, "registry_error", err.Error())
		return
	}
	if pool == nil {
		writeAPIError(w, http.StatusNotFound, "no_pool", "This host knows no Claude pool.")
		return
	}
	var body []byte
	if r.Method == http.MethodPost {
		if body, err = io.ReadAll(http.MaxBytesReader(w, r.Body, apiRequestBodyLimit)); err != nil {
			writeAPIError(w, http.StatusBadRequest, "invalid_json", "Send {account}.")
			return
		}
	}
	route := accountRoute{Provider: "claude", Proxy: d.poolProxyConfig(*pool)}
	if route.Proxy.Management == nil {
		holder, ok := d.pairedHost(pool.OriginHost)
		if r.URL.Query().Get("relayed") != "" || !ok {
			writeAPIError(w, http.StatusConflict, "pool_unreachable", fmt.Sprintf("This host cannot read the %s proxy's accounts and is not paired with %s.", pool.Proxy, d.hostNames()(pool.OriginHost)))
			return
		}
		query := r.URL.Query()
		query.Set("relayed", "1")
		d.forwardHostRequest(w, r, holder, r.Method, query, body)
		return
	}
	switch r.Method {
	case http.MethodGet:
		options, problem := d.accountOptions(route, r.URL.Query().Get("fable") == "1")
		writeDashboardJSON(w, http.StatusOK, claudePoolAccounts{Options: options, Problem: problem})
	case http.MethodPost:
		var request struct {
			Account string `json:"account"`
		}
		if json.Unmarshal(body, &request) != nil || request.Account == "" {
			writeAPIError(w, http.StatusBadRequest, "invalid_json", "Send {account}.")
			return
		}
		pin, err := d.accountPin(r.Context(), route, request.Account)
		if err != nil {
			writeActionResult(w, actionResult{}, err)
			return
		}
		writeDashboardJSON(w, http.StatusOK, claudePoolAccounts{Pin: pin})
	default:
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use GET for the accounts and POST to pin one.")
	}
}
