package daemon

import (
	"context"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/claudehost/claudehosttest"
	"github.com/zm2231/agenthail/internal/proxyacct"
	"github.com/zm2231/agenthail/internal/proxyacct/proxyaccttest"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/testkit"
)

func allowLoopbackPool(t *testing.T) {
	t.Helper()
	t.Setenv("ANTHROPIC_BASE_URL", "")
	t.Setenv("ANTHROPIC_AUTH_TOKEN", "")
	refuseLoopbackPool = false
	t.Cleanup(func() { refuseLoopbackPool = true })
}

func setPool(t *testing.T, node *moveNode, value string) {
	t.Helper()
	if response := postAction(t, node.handler, map[string]any{"action": "claude-pool", "proxy": "shared", "value": value}); response.Code != http.StatusOK {
		t.Fatalf("claude-pool %s: status=%d body=%s", value, response.Code, response.Body.String())
	}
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

func TestThePoolRefusesAProxyOnlyThisComputerCanReach(t *testing.T) {
	t.Setenv("ANTHROPIC_BASE_URL", "")
	proxy := accountsProxy(t, 0.10, 0.10, nil)
	node, _, _ := limitNodeWith(t, "10", proxyEntry(t, proxy))
	response := postAction(t, node.handler, map[string]any{"action": "claude-pool", "proxy": "shared", "value": "on"})
	if response.Code != http.StatusConflict || !strings.Contains(response.Body.String(), "proxy_loopback") {
		t.Fatalf("status=%d body=%s", response.Code, response.Body.String())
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
	linkAction(t, server, map[string]string{"action": "claude-pool", "proxy": "shared", "value": "on"})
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

	linkAction(t, laptop, map[string]string{"action": "claude-pool", "proxy": "shared", "value": "off"})
	testkit.Eventually(t, "the server takes the laptop's later off", 10*time.Second, func() bool {
		pool, err := server.reg.ClaudePool()
		return err == nil && pool != nil && !pool.On
	})
}
