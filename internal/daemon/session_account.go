package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/daemon/usage"
	"github.com/zm2231/agenthail/internal/poll"
	"github.com/zm2231/agenthail/internal/proxyacct"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

const (
	accountFromSession = "session"
	accountFromProject = "project"
)

// accountRoute is the proxy a session's requests go through, for its
// provider. Why says what keeps a session from any proxy.
type accountRoute struct {
	Provider string
	Proxy    proxyacct.Config
	Why      string
}

func (r accountRoute) routed() bool { return r.Why == "" }

type accountChoice struct {
	Pin    *registry.AccountPin
	Source string
}

func (c accountChoice) prefix() string {
	if c.Pin == nil {
		return ""
	}
	return c.Pin.Prefix
}

func (d *Daemon) configuredProxies() []proxyacct.Config {
	home, err := os.UserHomeDir()
	if err != nil {
		return nil
	}
	configs, err := surface.ConfiguredProxies(home)
	if err != nil {
		d.log.Printf("read configured proxies: %s", err)
	}
	return configs
}

func proxyNamed(configs []proxyacct.Config, name string) (proxyacct.Config, bool) {
	for _, config := range configs {
		if config.Name == name {
			return config, true
		}
	}
	return proxyacct.Config{}, false
}

func (d *Daemon) claudeRootRoute(root string) accountRoute {
	route := accountRoute{Provider: "claude"}
	found, ok := surface.ClaudeConfigRootFor(d.currentClaudeConfigRoots(), root)
	if !ok || found.Proxy == "" {
		route.Why = "its Claude config directory signs in directly, through no proxy"
		return route
	}
	config, ok := proxyNamed(d.configuredProxies(), found.Proxy)
	if !ok {
		route.Why = fmt.Sprintf("the %s proxy its Claude config directory names is not configured here", found.Proxy)
		return route
	}
	route.Proxy = config
	return route
}

func (d *Daemon) codexRoute() accountRoute {
	route := accountRoute{Provider: "codex"}
	reader, ok := d.adapters().ForSurface(surface.KindCodex).(interface{ ProviderBaseURL() string })
	if !ok {
		route.Why = "this host runs no Codex"
		return route
	}
	config, ok := proxyacct.Match(d.configuredProxies(), reader.ProviderBaseURL())
	if !ok {
		route.Why = "Codex here reaches its models through no configured proxy"
		return route
	}
	route.Proxy = config
	return route
}

func (d *Daemon) sessionAccountRoute(session *surface.Session) accountRoute {
	switch session.Surface {
	case surface.KindClaude:
		if launch, found, err := d.Registry.SessionLaunch(session.ID); err != nil {
			d.log.Printf("read how Claude session %s started: %s", session.ID, err)
		} else if found && launch.Pooled() {
			return d.poolRoute(launch.Proxy)
		} else if found && session.Transcript != "" {
			route := d.claudeRootRoute(filepath.Dir(filepath.Dir(filepath.Dir(session.Transcript))))
			if !route.routed() {
				route.Why = "it last started on its own sign-in, not the Claude pool: " + launch.Why
			}
			return route
		}
		if session.Transcript == "" {
			return accountRoute{Provider: "claude", Why: "the conversation has no transcript in a Claude config directory yet"}
		}
		return d.claudeRootRoute(filepath.Dir(filepath.Dir(filepath.Dir(session.Transcript))))
	case surface.KindCodex:
		return d.codexRoute()
	}
	return accountRoute{Why: fmt.Sprintf("a %s session picks no proxy account", session.Surface)}
}

func (d *Daemon) projectAccount(projectID string, route accountRoute) (*registry.AccountPin, error) {
	if projectID == "" {
		return nil, nil
	}
	value, err := d.Registry.ProjectSettingValue(projectID, registry.ProjectSettingAccounts)
	if err != nil {
		return nil, err
	}
	accounts, err := registry.ParseProjectAccounts(value)
	if err != nil {
		return nil, err
	}
	if pin, ok := accounts[route.Provider]; ok && pin.Proxy == route.Proxy.Name {
		return &pin, nil
	}
	return nil, nil
}

// sessionAccount is the account a session's requests go to: its own pin,
// else its project's default on the same proxy, else the proxy's own pick.
func (d *Daemon) sessionAccount(session *surface.Session, route accountRoute) (accountChoice, error) {
	if !route.routed() {
		return accountChoice{}, nil
	}
	pin, err := d.Registry.SessionAccount(session.ID)
	if err != nil {
		return accountChoice{}, err
	}
	if pin != nil && pin.Provider == route.Provider && pin.Proxy == route.Proxy.Name {
		if pin.Automatic() {
			return accountChoice{Source: accountFromSession}, nil
		}
		return accountChoice{Pin: pin, Source: accountFromSession}, nil
	}
	project, _, err := d.recordedProject(session.ID)
	if err != nil || project == nil {
		return accountChoice{}, err
	}
	if pin, err = d.projectAccount(project.ID, route); err != nil || pin == nil {
		return accountChoice{}, err
	}
	return accountChoice{Pin: pin, Source: accountFromProject}, nil
}

func (d *Daemon) sessionModelPrefix(sessionID string) string {
	session, err := d.Registry.Session(sessionID)
	if err != nil {
		return ""
	}
	choice, err := d.sessionAccount(session, d.sessionAccountRoute(session))
	if err != nil {
		d.log.Printf("read the proxy account of %s: %s", sessionID, err)
	}
	return choice.prefix()
}

// codexStartModelPrefix is the project default a new Codex thread starts on,
// when Codex here reaches that default's proxy.
func (d *Daemon) codexStartModelPrefix(options surface.SessionStartOptions) string {
	route := d.codexRoute()
	if !route.routed() || options.Cwd == "" {
		return ""
	}
	project, err := d.sessionProject(surface.Session{Surface: surface.KindCodex, Cwd: options.Cwd})
	if err != nil || project == nil {
		return ""
	}
	pin, err := d.projectAccount(project.ID, route)
	if err != nil || pin == nil {
		return ""
	}
	return pin.Prefix
}

func (d *Daemon) routeAccounts(adapters []surface.Surface) {
	for _, adapter := range adapters {
		router, ok := adapter.(interface{ RouteAccounts(surface.AccountRoutes) })
		if !ok {
			continue
		}
		switch adapter.Name() {
		case surface.KindClaude:
			router.RouteAccounts(surface.AccountRoutes{Launch: d.claudeLaunch})
		case surface.KindCodex:
			router.RouteAccounts(surface.AccountRoutes{Session: d.sessionModelPrefix, Start: d.codexStartModelPrefix})
		}
	}
}

// accountPin is the pin for one of the proxy's accounts, giving the account
// a prefix first when it has none. A proxy that serves prefixed accounts only
// under their prefix would drop that account from its own pick, so it is not
// given one there.
func (d *Daemon) accountPin(ctx context.Context, route accountRoute, accountID string) (*registry.AccountPin, error) {
	if pool, ok := d.poolForward(route); ok {
		return d.poolHolderPin(ctx, pool, route, accountID)
	}
	entry := d.proxyUsage.Entry(route.Proxy)
	reading := d.proxyUsage.Read(ctx, route.Proxy, time.Now())
	if reading.Err != nil {
		return nil, actionFailed(http.StatusBadGateway, "proxy_unreadable", fmt.Sprintf("the %s proxy: %s", route.Proxy.Name, proxyWriteProblem(route.Proxy, reading.Err)))
	}
	var account *proxyacct.Account
	for i := range reading.Accounts {
		if reading.Accounts[i].ID == accountID && reading.Accounts[i].Provider == route.Provider {
			account = &reading.Accounts[i]
		}
	}
	if account == nil {
		return nil, actionFailed(http.StatusNotFound, "account_not_found", fmt.Sprintf("the %s proxy has no %s account %s", route.Proxy.Name, route.Provider, accountID))
	}
	if account.Status == proxyacct.StatusDisabled {
		return nil, actionFailed(http.StatusConflict, "account_disabled", fmt.Sprintf("%s is turned off on the %s proxy", account.Label, route.Proxy.Name))
	}
	client := entry.Client()
	prefix, err := client.Prefix(ctx, account.ID)
	if err != nil {
		return nil, actionFailed(http.StatusBadGateway, "proxy_unreadable", fmt.Sprintf("read the prefix of %s: %s", account.Label, proxyWriteProblem(route.Proxy, err)))
	}
	if prefix == "" {
		if prefix, err = d.givePrefix(ctx, route, client, *account, reading.Accounts); err != nil {
			return nil, err
		}
	}
	return &registry.AccountPin{Provider: route.Provider, Proxy: route.Proxy.Name, Account: account.ID, Prefix: prefix, Label: account.Label}, nil
}

func (d *Daemon) givePrefix(ctx context.Context, route accountRoute, client proxyacct.Proxy, account proxyacct.Account, all []proxyacct.Account) (string, error) {
	forced, err := client.ForcesPrefix(ctx)
	if err != nil {
		return "", actionFailed(http.StatusBadGateway, "proxy_unreadable", fmt.Sprintf("read whether the %s proxy forces model prefixes: %s", route.Proxy.Name, proxyWriteProblem(route.Proxy, err)))
	}
	if forced {
		return "", actionFailed(http.StatusConflict, "prefix_would_hide_account", fmt.Sprintf("%s has no model prefix, and the %s proxy serves prefixed accounts only under their prefix, so giving it one would take it out of the proxy's own pick; give it a prefix on the proxy first", account.Label, route.Proxy.Name))
	}
	var taken []string
	for _, other := range all {
		if other.ID == account.ID {
			continue
		}
		prefix, err := client.Prefix(ctx, other.ID)
		if err != nil {
			return "", actionFailed(http.StatusBadGateway, "proxy_unreadable", fmt.Sprintf("read the prefix of %s: %s", other.Label, proxyWriteProblem(route.Proxy, err)))
		}
		if prefix != "" {
			taken = append(taken, prefix)
		}
	}
	prefix := proxyacct.NewPrefix(account.Label, taken)
	if err := client.SetPrefix(ctx, account.ID, prefix); err != nil {
		return "", actionFailed(http.StatusBadGateway, "prefix_not_written", fmt.Sprintf("give %s the prefix %s: %s", account.Label, prefix, proxyWriteProblem(route.Proxy, err)))
	}
	d.log.Printf("gave %s on the %s proxy the model prefix %s", account.Label, route.Proxy.Name, prefix)
	err = poll.Until(ctx, 200*time.Millisecond, func() (bool, error) {
		served, err := client.Prefix(ctx, account.ID)
		return served == prefix, err
	})
	if err != nil {
		return "", actionFailed(http.StatusBadGateway, "prefix_not_served", fmt.Sprintf("the %s proxy took the prefix %s for %s but does not serve it yet: %s", route.Proxy.Name, prefix, account.Label, err))
	}
	return prefix, nil
}

// doSessionAccount pins the session to one account, to the proxy's own pick
// (account "auto"), or back to its project's default (account ""). A session
// a process holds moves from its next request; one none holds, at its next
// open. Its config root never changes.
func (d *Daemon) doSessionAccount(ctx context.Context, session *surface.Session, account string) (actionResult, error) {
	route := d.sessionAccountRoute(session)
	if !route.routed() {
		return actionResult{}, actionFailed(http.StatusConflict, "account_unroutable", fmt.Sprintf("%s cannot pick an account: %s", d.resolveDisplay(session.ID), route.Why))
	}
	before, err := d.sessionAccount(session, route)
	if err != nil {
		return actionResult{}, err
	}
	var pin *registry.AccountPin
	switch account {
	case "":
	case "auto":
		pin = &registry.AccountPin{Provider: route.Provider, Proxy: route.Proxy.Name}
	default:
		if pin, err = d.accountPin(ctx, route, account); err != nil {
			return actionResult{}, err
		}
	}
	previous, err := d.Registry.SessionAccount(session.ID)
	if err != nil {
		return actionResult{}, err
	}
	if err := d.Registry.SetSessionAccount(session.ID, pin); err != nil {
		return actionResult{}, err
	}
	after, err := d.sessionAccount(session, route)
	if err != nil {
		return actionResult{}, err
	}
	if err := d.switchAccount(ctx, session, before.prefix(), after.prefix()); err != nil {
		if restoreErr := d.Registry.SetSessionAccount(session.ID, previous); restoreErr != nil {
			d.log.Printf("restore the account pin of %s: %s", session.ID, restoreErr)
		}
		return actionResult{}, err
	}
	return actionOK(map[string]any{"ok": true, "account": accountView(after)}), nil
}

func (d *Daemon) switchAccount(ctx context.Context, session *surface.Session, from, to string) error {
	if from == to {
		return nil
	}
	adapter, err := d.adapters().For(session)
	if err != nil {
		return err
	}
	switcher, ok := adapter.(surface.AccountSwitcher)
	if !ok {
		return actionFailed(http.StatusConflict, "account_unroutable", fmt.Sprintf("a %s session cannot switch accounts", session.Surface))
	}
	if err := switcher.SwitchAccount(ctx, session, from, to); err != nil {
		if errors.Is(err, surface.ErrUnsupported) {
			return actionFailed(http.StatusConflict, "account_unroutable", err.Error())
		}
		return actionFailed(http.StatusBadGateway, "account_not_switched", err.Error())
	}
	return nil
}

type sessionAccountView struct {
	Account string `json:"account,omitempty"`
	Label   string `json:"label,omitempty"`
	Prefix  string `json:"prefix,omitempty"`
	Source  string `json:"source,omitempty"`
}

func accountView(choice accountChoice) sessionAccountView {
	view := sessionAccountView{Source: choice.Source}
	if choice.Pin != nil {
		view.Account, view.Label, view.Prefix = choice.Pin.Account, choice.Pin.Label, choice.Pin.Prefix
	}
	return view
}

// sessionAccountSetting is the account a session's requests go to now, where
// that choice comes from, its project's default, and the accounts of its
// proxy it can pick, as the proxy last answered.
type sessionAccountSetting struct {
	Provider       string              `json:"provider"`
	Proxy          string              `json:"proxy"`
	Pool           bool                `json:"pool,omitempty"`
	Current        sessionAccountView  `json:"current"`
	Project        *sessionAccountView `json:"project,omitempty"`
	Options        []accountOption     `json:"options"`
	OptionsProblem *accountsProblem    `json:"optionsProblem,omitempty"`
}

// accountsProblem is a proxyacct problem, or "reading" before the proxy's
// first answer, or "no_accounts" when it has none of the provider's enabled.
type accountsProblem struct {
	Problem string `json:"problem"`
	Message string `json:"message"`
	Fix     string `json:"fix,omitempty"`
}

type accountOption struct {
	Account string `json:"account"`
	Label   string `json:"label"`
	Room    bool   `json:"room"`
}

func (d *Daemon) sessionAccountSetting(ctx context.Context, session *surface.Session) (*sessionAccountSetting, error) {
	route := d.sessionAccountRoute(session)
	if !route.routed() {
		return nil, nil
	}
	current, err := d.sessionAccount(session, route)
	if err != nil {
		return nil, err
	}
	setting := &sessionAccountSetting{Provider: route.Provider, Proxy: route.Proxy.Name, Current: accountView(current), Options: []accountOption{}}
	if project, _, err := d.recordedProject(session.ID); err == nil && project != nil {
		if pin, err := d.projectAccount(project.ID, route); err == nil && pin != nil {
			view := accountView(accountChoice{Pin: pin, Source: accountFromProject})
			setting.Project = &view
		}
	}
	setting.Pool = setting.Proxy == d.launchedPoolProxy(session.ID)
	fable := fableModel(session.ConfiguredModel)
	if pool, ok := d.poolForward(route); ok {
		setting.Options, setting.OptionsProblem = d.poolHolderOptions(ctx, pool, route, fable)
	} else {
		setting.Options, setting.OptionsProblem = d.accountOptions(route, fable)
	}
	return setting, nil
}

// accountOptions are the accounts of the route's proxy a session can pick,
// as the proxy last answered.
func (d *Daemon) accountOptions(route accountRoute, fable bool) ([]accountOption, *accountsProblem) {
	now := time.Now()
	reading := d.proxyUsage.Cached(route.Proxy, now)
	if reading == nil {
		return []accountOption{}, &accountsProblem{Problem: usage.ReadingProblem, Message: fmt.Sprintf("Reading the %s proxy's accounts.", route.Proxy.Name)}
	}
	if reading.Err != nil {
		message, fix := usage.ProxyProblemText(route.Proxy, reading.Err)
		return []accountOption{}, &accountsProblem{Problem: string(proxyacct.ProblemOf(reading.Err)), Message: message, Fix: fix}
	}
	options := []accountOption{}
	for _, account := range reading.Accounts {
		if account.Provider != route.Provider || account.Status == proxyacct.StatusDisabled {
			continue
		}
		options = append(options, accountOption{Account: account.ID, Label: account.Label, Room: proxyacct.HasRoom(account, now, fable)})
	}
	if len(options) == 0 {
		return options, &accountsProblem{Problem: "no_accounts", Message: fmt.Sprintf("The %s proxy has no enabled %s account.", route.Proxy.Name, route.Provider)}
	}
	return options, nil
}

// projectAccountsValue is the project's accounts setting with one provider's
// default changed: request.Value names an account of the proxy the provider
// reaches here, "" leaves the provider to the proxy's own pick.
func (d *Daemon) projectAccountsValue(ctx context.Context, request projectRequest) (string, error) {
	provider := request.Surface
	if provider != "claude" && provider != "codex" {
		return "", invalidRequest("the accounts setting names the surface it is for: claude or codex")
	}
	current, err := d.Registry.ProjectSettingValue(request.ProjectID, registry.ProjectSettingAccounts)
	if err != nil {
		return "", err
	}
	accounts, err := registry.ParseProjectAccounts(current)
	if err != nil {
		return "", err
	}
	if request.Value == "" {
		delete(accounts, provider)
	} else {
		route, err := d.providerRoute(provider, request.Proxy)
		if err != nil {
			return "", err
		}
		pin, err := d.accountPin(ctx, route, request.Value)
		if err != nil {
			return "", err
		}
		accounts[provider] = *pin
	}
	if len(accounts) == 0 {
		return "", nil
	}
	encoded, err := json.Marshal(accounts)
	return string(encoded), err
}

// providerRoute is the proxy a provider's sessions reach on this host: for
// Claude, the one proxy its config directories or the pool run through, or
// the one named.
func (d *Daemon) providerRoute(provider, proxy string) (accountRoute, error) {
	if provider == "codex" {
		route := d.codexRoute()
		if !route.routed() {
			return route, actionFailed(http.StatusConflict, "account_unroutable", route.Why)
		}
		if proxy != "" && proxy != route.Proxy.Name {
			return route, actionFailed(http.StatusConflict, "account_unroutable", fmt.Sprintf("Codex here reaches the %s proxy, not %s", route.Proxy.Name, proxy))
		}
		return route, nil
	}
	var names []string
	for _, root := range d.currentClaudeConfigRoots() {
		if root.Proxy != "" && !slices.Contains(names, root.Proxy) {
			names = append(names, root.Proxy)
		}
	}
	if pool, err := d.Registry.ClaudePool(); err == nil && pool != nil && pool.On {
		if name := d.poolProxyConfig(*pool).Name; !slices.Contains(names, name) {
			names = append(names, name)
		}
	}
	switch {
	case proxy != "" && !slices.Contains(names, proxy):
		return accountRoute{}, actionFailed(http.StatusConflict, "account_unroutable", fmt.Sprintf("no Claude config directory or pool here runs through the %s proxy", proxy))
	case proxy == "" && len(names) == 1:
		proxy = names[0]
	case proxy == "" && len(names) == 0:
		return accountRoute{}, actionFailed(http.StatusConflict, "account_unroutable", "no Claude config directory or pool here runs through a proxy")
	case proxy == "":
		return accountRoute{}, invalidRequest(fmt.Sprintf("Claude config directories here run through %s; name the proxy", strings.Join(names, ", ")))
	}
	config, ok := d.proxyConfigNamed(proxy)
	if !ok {
		return accountRoute{}, actionFailed(http.StatusConflict, "account_unroutable", fmt.Sprintf("the %s proxy is not configured here", proxy))
	}
	return accountRoute{Provider: "claude", Proxy: config}, nil
}
