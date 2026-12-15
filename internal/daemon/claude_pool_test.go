package daemon

import (
	"context"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/claudehost/claudehosttest"
	"github.com/zm2231/agenthail/internal/extension"
	"github.com/zm2231/agenthail/internal/proxyacct"
	"github.com/zm2231/agenthail/internal/proxyacct/proxyaccttest"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/testkit"
)

func allowLoopbackPool(t *testing.T) {
	t.Helper()
	t.Setenv("ANTHROPIC_BASE_URL", "")
	t.Setenv("ANTHROPIC_AUTH_TOKEN", "")
	refuseLoopbackPool = false
	t.Cleanup(func() { refuseLoopbackPool = true })
}

func poolExtension(id string) *mcpCaller {
	return &mcpCaller{session: surface.ExtensionSender(id, id), capabilities: []string{"control.all"}, extension: id}
}

func switchPool(t *testing.T, d *Daemon, on bool) {
	t.Helper()
	if _, err := d.mcpClaudePool(context.Background(), poolExtension(claudePoolExtension), mcpClaudePoolInput{mcpWrite: mcpWrite{ClientRequestID: fmt.Sprintf("pool-%v-%d", on, time.Now().UnixNano())}, Proxy: "shared", On: &on}); err != nil {
		t.Fatalf("turn the pool %v: %v", on, err)
	}
}

func setPool(t *testing.T, node *moveNode, value string) {
	t.Helper()
	switchPool(t, node.daemon, value == "on")
}

func lastSpawn(t *testing.T, node *moveNode, sessionID string) claudehosttest.Spawn {
	t.Helper()
	spawns := node.host.Spawns(t, sessionID)
	if len(spawns) == 0 {
		t.Fatalf("no Claude started for %s", sessionID)
	}
	return spawns[len(spawns)-1]
}

func sessionLaunch(t *testing.T, node *moveNode, sessionID string) registry.SessionLaunch {
	t.Helper()
	launch, found, err := node.reg.SessionLaunch(sessionID)
	if err != nil || !found {
		t.Fatalf("launch=%+v found=%v err=%v", launch, found, err)
	}
	return launch
}

func TestThePoolCarriesHostedSessionsInTheirOwnRootsAndKeepsTheirAccountChoice(t *testing.T) {
	allowLoopbackPool(t)
	proxy := accountsProxy(t, 0.10, 0.10, map[string]string{"claude-dev.json": "dev"})
	node, _, _ := limitNodeWith(t, "10", proxyEntry(t, proxy))
	setPool(t, node, "on")

	session := startMovable(t, node)
	env := lastSpawn(t, node, session.ID).Env()
	if env["ANTHROPIC_BASE_URL"] != proxy.Server.URL || env["ANTHROPIC_AUTH_TOKEN"] != proxyaccttest.ClientKey {
		t.Fatalf("a session in its own root started with base URL %q and token %q", env["ANTHROPIC_BASE_URL"], env["ANTHROPIC_AUTH_TOKEN"])
	}
	headers := strings.Split(env["ANTHROPIC_CUSTOM_HEADERS"], "\n")
	if headers[0] != "X-Agenthail-Session: "+session.ID || headers[len(headers)-1] != "X-Agenthail-Role: main" {
		t.Fatalf("headers=%q", headers)
	}
	if launch := sessionLaunch(t, node, session.ID); launch.Proxy != "shared" {
		t.Fatalf("launch=%+v", launch)
	}
	if _, ok := env["CLAUDE_CODE_PROMPT_CACHE_TTL"]; ok {
		t.Fatal("the pool sets the cache TTL itself; the launch must not")
	}

	awaitProxyReading(t, node.daemon)
	if response := postAction(t, node.handler, map[string]any{"action": "session-account", "sessionId": session.ID, "account": "claude-dev.json"}); response.Code != http.StatusOK {
		t.Fatalf("session-account status=%d body=%s", response.Code, response.Body.String())
	}
	if got := hostPrefix(t, node, session.ID); got != "dev" {
		t.Fatalf("a pooled session pinned to an account sends prefix %q", got)
	}
	account, _ := serveSessionSettings(t, node.daemon, session.ID)["account"].(map[string]any)
	if account["pool"] != true || account["proxy"] != "shared" {
		t.Fatalf("settings account=%v", account)
	}

	if _, err := node.daemon.moveSessionToRoot(context.Background(), sessionMoveRequest{SessionID: session.ID, Root: "pool"}); err != nil {
		t.Fatal(err)
	}
	if env := lastSpawn(t, node, session.ID).Env(); env["ANTHROPIC_AUTH_TOKEN"] == proxyaccttest.ClientKey || env["ANTHROPIC_CUSTOM_HEADERS"] != "" {
		t.Fatalf("a root that already runs through a proxy was wrapped in the pool: %v", env)
	}
	if launch := sessionLaunch(t, node, session.ID); launch.Pooled() || !strings.Contains(launch.Why, "already runs through the shared proxy") {
		t.Fatalf("launch=%+v", launch)
	}
	if got := hostPrefix(t, node, session.ID); got != "dev" {
		t.Fatalf("the pin to the proxy root's own proxy was lost: prefix %q", got)
	}

	setPool(t, node, "off")
	if _, err := node.daemon.moveSessionToRoot(context.Background(), sessionMoveRequest{SessionID: session.ID, Root: "work"}); err != nil {
		t.Fatal(err)
	}
	if env := lastSpawn(t, node, session.ID).Env(); env["ANTHROPIC_AUTH_TOKEN"] == proxyaccttest.ClientKey || env["ANTHROPIC_BASE_URL"] == proxy.Server.URL {
		t.Fatalf("with the pool off the next start still went through it: %v", env)
	}
	settings := serveSessionSettings(t, node.daemon, session.ID)
	unavailable, _ := settings["unavailable"].(map[string]any)
	if why, _ := unavailable["account"].(string); !strings.Contains(why, "the Claude pool is off") {
		t.Fatalf("settings=%v", settings)
	}
}

func TestASessionStartsOnItsOwnSignInAndSaysWhyWhenThePoolDoesNotAnswer(t *testing.T) {
	allowLoopbackPool(t)
	proxy := accountsProxy(t, 0.10, 0.10, nil)
	node, _, _ := limitNodeWith(t, "10", proxyEntry(t, proxy))
	gone := httptest.NewServer(http.NotFoundHandler())
	gone.Close()
	if _, err := node.reg.SetClaudePool(registry.ClaudePool{Proxy: "elsewhere", URL: gone.URL, ClientKey: "k", On: true}); err != nil {
		t.Fatal(err)
	}
	session := startMovable(t, node)
	if env := lastSpawn(t, node, session.ID).Env(); env["ANTHROPIC_AUTH_TOKEN"] == "k" {
		t.Fatalf("a session started through a pool that did not answer: %v", env)
	}
	if launch := sessionLaunch(t, node, session.ID); launch.Pooled() || !strings.Contains(launch.Why, "did not answer") {
		t.Fatalf("launch=%+v", launch)
	}
}

func TestOnlyThePoolExtensionTurnsThePoolOnAndNeverForAProxyOnlyThisComputerReaches(t *testing.T) {
	t.Setenv("ANTHROPIC_BASE_URL", "")
	proxy := accountsProxy(t, 0.10, 0.10, nil)
	node, _, _ := limitNodeWith(t, "10", proxyEntry(t, proxy))
	if response := postAction(t, node.handler, map[string]any{"action": "claude-pool", "proxy": "shared", "value": "on"}); response.Code != http.StatusForbidden {
		t.Fatalf("a client turned the pool on: status=%d body=%s", response.Code, response.Body.String())
	}
	on := true
	if _, err := node.daemon.mcpClaudePool(context.Background(), poolExtension("forge"), mcpClaudePoolInput{mcpWrite: mcpWrite{ClientRequestID: "other"}, Proxy: "shared", On: &on}); err == nil || !strings.Contains(err.Error(), "claude-pool extension") {
		t.Fatalf("another extension turned the pool on: %v", err)
	}
	_, err := node.daemon.mcpClaudePool(context.Background(), poolExtension(claudePoolExtension), mcpClaudePoolInput{mcpWrite: mcpWrite{ClientRequestID: "loopback"}, Proxy: "shared", On: &on})
	if err == nil || !strings.Contains(err.Error(), "names this computer only") {
		t.Fatalf("a loopback proxy became the pool: %v", err)
	}
	if pool, err := node.reg.ClaudePool(); err != nil || pool != nil {
		t.Fatalf("pool=%+v err=%v", pool, err)
	}
}

func TestThePoolReachesPairedHostsButNoDeviceAndAPairedHostPinsThroughThePoolsHost(t *testing.T) {
	allowLoopbackPool(t)
	laptop, server := linkedFederation(t)
	proxy := accountsProxy(t, 0.10, 0.10, map[string]string{"claude-dev.json": "dev"})
	home, err := os.UserHomeDir()
	if err != nil {
		t.Fatal(err)
	}
	writeUsageFixture(t, map[string]string{filepath.Join(home, ".agenthail", "config.json"): `{"proxies":[` + proxyEntry(t, proxy)(home) + `]}`})
	switchPool(t, server.daemon, true)
	testkit.Eventually(t, "the laptop takes the server's pool", 10*time.Second, func() bool {
		pool, err := laptop.reg.ClaudePool()
		return err == nil && pool != nil && pool.On && pool.ClientKey == proxyaccttest.ClientKey && pool.OriginHost == server.daemon.hostIdentity().ID
	})
	if body := server.request(t, http.MethodGet, "/api/v1/snapshot?fresh=1", nil).Body.String(); strings.Contains(body, proxyaccttest.ClientKey) {
		t.Fatal("a device's snapshot carries the pool's client key")
	}
	pool, err := laptop.reg.ClaudePool()
	if err != nil {
		t.Fatal(err)
	}
	route := accountRoute{Provider: "claude", Proxy: proxyacct.Config{Name: "shared", Kind: "cliproxyapi", URL: proxy.Server.URL}}
	if _, ok := laptop.daemon.poolForward(route); !ok {
		t.Fatal("a host without the pool proxy's key does not ask the pool's host")
	}
	pin, err := laptop.daemon.poolHolderPin(context.Background(), pool, route, "claude-dev.json")
	if err != nil || pin.Account != "claude-dev.json" || pin.Prefix != "dev" || pin.Proxy != "shared" {
		t.Fatalf("pin=%+v err=%v", pin, err)
	}

	switchPool(t, laptop.daemon, false)
	testkit.Eventually(t, "the server takes the laptop's later off", 10*time.Second, func() bool {
		pool, err := server.reg.ClaudePool()
		return err == nil && pool != nil && !pool.On
	})
}

func TestTheClaudePoolExtensionTurnsThePoolOnThroughItsToolAndNoOtherExtensionOrSessionCan(t *testing.T) {
	allowLoopbackPool(t)
	f := startExtensionFixtureWith(t, map[string]string{
		"server.ts": "export default function (ah: any) {\n  ah.action('pool', (input: any) => ah.call('agenthail_claude_pool', input ?? {}));\n}\n",
	})
	proxy := accountsProxy(t, 0.10, 0.10, nil)
	home := os.Getenv("HOME")
	writeUsageFixture(t, map[string]string{filepath.Join(home, ".agenthail", "config.json"): `{"proxies":[` + proxyEntry(t, proxy)(home) + `]}`})
	poolServer := "export default function (ah: any) {\n  ah.action('pool', (input: any) => ah.call('agenthail_claude_pool', input ?? {}));\n}\n"
	writeToolExtension(t, f.home, claudePoolExtension, `{"label": "Claude account pool", "capabilities": ["control.all"]}`, poolServer)
	if err := os.WriteFile(filepath.Join(extension.Workspace(f.home), claudePoolExtension, "ui.html"), []byte(`<!doctype html>`), 0o600); err != nil {
		t.Fatal(err)
	}
	for id, capabilities := range map[string][]string{"fixture": {"read.all", "control.all"}, claudePoolExtension: {"control.all"}} {
		if err := f.d.extensions.approvals.Grant(id, extension.Manifest{Capabilities: capabilities}); err != nil {
			t.Fatal(err)
		}
	}
	if err := f.d.reloadExtensions(context.Background()); err != nil {
		t.Fatal(err)
	}
	f.awaitAllLoaded(t, "fixture", claudePoolExtension)

	if status, body := f.action(t, "pool", map[string]any{"proxy": "shared", "on": true}); status == http.StatusOK && !strings.Contains(string(body["error"]), "claude-pool extension") {
		t.Fatalf("another extension with control.all turned the pool on: %d %s", status, body)
	}
	response, body := requestTo(t, f.pageOf(t, claudePoolExtension), http.MethodPost, "/a/pool", "secret", map[string]any{"proxy": "shared", "on": true})
	if response.StatusCode != http.StatusOK || !strings.Contains(string(body), `"on":true`) || strings.Contains(string(body), proxyaccttest.ClientKey) {
		t.Fatalf("the claude-pool extension's switch answered %d %s", response.StatusCode, body)
	}
	if pool, err := f.d.Registry.ClaudePool(); err != nil || pool == nil || !pool.On || pool.ClientKey != proxyaccttest.ClientKey {
		t.Fatalf("pool=%+v err=%v", pool, err)
	}
	if _, body := requestTo(t, f.pageOf(t, claudePoolExtension), http.MethodPost, "/a/pool", "secret", map[string]any{}); !strings.Contains(string(body), `"proxy":"shared"`) || strings.Contains(string(body), proxyaccttest.ClientKey) {
		t.Fatalf("reading the pool answered %s", body)
	}

	from, err := f.d.Registry.Session("from")
	if err != nil {
		t.Fatal(err)
	}
	session := mcpSession(t, f.server, issueMCPToken(t, f.d, *from))
	if names := listedToolNames(t, session); slices.Contains(names, "agenthail_claude_pool") {
		t.Fatalf("a session is offered the pool switch: %v", names)
	}
	if result, err := session.CallTool(t.Context(), callParams("agenthail_claude_pool", map[string]any{"proxy": "shared", "on": false})); err == nil && !result.IsError {
		t.Fatalf("a session turned the pool off: %+v", result)
	}
}
