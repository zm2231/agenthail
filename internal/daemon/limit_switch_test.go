package daemon

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/claudehost"
	"github.com/zm2231/agenthail/internal/proxyacct/proxyaccttest"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/testkit"
)

// accountsProxy serves two Claude accounts, dev and team, whose session
// windows stand at the given utilizations under a 60% ceiling. A prefix
// given is the account's already.
func accountsProxy(t *testing.T, dev, team float64, prefixes map[string]string) *proxyaccttest.Proxy {
	t.Helper()
	proxy := proxyaccttest.New(t)
	now := time.Now().UTC()
	file := func(name, email string, session float64) map[string]any {
		entry := map[string]any{"name": name, "provider": "claude", "email": email, "status": "active", "quota_ceiling": map[string]float64{"5h": 60, "7d": 60},
			"quota": map[string]any{"observed_at": now.Format(time.RFC3339), "signals": map[string]string{
				"Anthropic-Ratelimit-Unified-5h-Utilization": fmt.Sprintf("%.2f", session), "Anthropic-Ratelimit-Unified-5h-Reset": fmt.Sprint(now.Add(3 * time.Hour).Unix()),
				"Anthropic-Ratelimit-Unified-7d-Utilization": "0.20", "Anthropic-Ratelimit-Unified-7d-Reset": fmt.Sprint(now.Add(50 * time.Hour).Unix()),
			}}}
		if prefix := prefixes[name]; prefix != "" {
			entry["prefix"] = prefix
		}
		return entry
	}
	encoded, err := json.Marshal(map[string]any{"files": []any{file("claude-dev.json", "dev@example.com", dev), file("claude-team.json", "team@example.com", team)}})
	if err != nil {
		t.Fatal(err)
	}
	proxy.Files.Store(string(encoded))
	return proxy
}

func proxyEntry(t *testing.T, proxy *proxyaccttest.Proxy) func(string) string {
	return func(home string) string {
		key := proxyaccttest.KeyFile(t, home, proxyaccttest.Key, 0o600)
		return `{"name":"shared","url":"` + proxy.Server.URL + `","management":{"file":"` + key + `"}}`
	}
}

func awaitProxyReading(t *testing.T, d *Daemon) {
	t.Helper()
	home, _ := os.UserHomeDir()
	configs, err := surface.ConfiguredProxies(home)
	if err != nil || len(configs) == 0 {
		t.Fatalf("configs=%+v err=%v", configs, err)
	}
	for _, config := range configs {
		testkit.Eventually(t, "the "+config.Name+" proxy's accounts", 10*time.Second, func() bool {
			reading := d.proxyUsage.Cached(config, time.Now())
			return reading != nil && reading.Err == nil
		})
	}
}

// proxySession is a session the Claude host runs in the pool root, which
// reaches the shared proxy, after an explicit move there.
func proxySession(t *testing.T, proxy *proxyaccttest.Proxy) (*moveNode, *surface.Session, string) {
	t.Helper()
	node, _, pool := limitNodeWith(t, "10", proxyEntry(t, proxy))
	started := startMovable(t, node)
	if _, err := node.daemon.moveSessionToRoot(context.Background(), sessionMoveRequest{SessionID: started.ID, Root: "pool"}); err != nil {
		t.Fatal(err)
	}
	session, err := node.reg.Session(started.ID)
	if err != nil {
		t.Fatal(err)
	}
	awaitProxyReading(t, node.daemon)
	return node, session, pool
}

func hostPrefix(t *testing.T, node *moveNode, sessionID string) string {
	t.Helper()
	listed, err := claudehost.NewClient(node.host.Home).Session(context.Background(), sessionID)
	if err != nil {
		t.Fatal(err)
	}
	return listed.ModelPrefix
}

func TestSwitchingASessionsAccountKeepsItsConfigRootAndGivesTheAccountAPrefix(t *testing.T) {
	proxy := accountsProxy(t, 0.10, 0.10, nil)
	node, session, pool := proxySession(t, proxy)

	response := postAction(t, node.handler, map[string]any{"action": "session-account", "sessionId": session.ID, "account": "claude-dev.json"})
	if response.Code != http.StatusOK || !strings.Contains(response.Body.String(), `"prefix":"dev"`) {
		t.Fatalf("session-account status=%d body=%s", response.Code, response.Body.String())
	}
	if writes := proxy.Writes(); len(writes) != 1 || writes[0] != `fields {"name":"claude-dev.json","prefix":"dev"}` {
		t.Fatalf("writes=%q", writes)
	}
	if transcriptUnder(pool, session.ID) == "" {
		t.Fatal("switching the account moved the session out of its config root")
	}
	if got := hostPrefix(t, node, session.ID); got != "dev" {
		t.Fatalf("the running session sends its model under prefix %q", got)
	}

	if response := postAction(t, node.handler, map[string]any{"action": "session-account", "sessionId": session.ID, "account": "auto"}); response.Code != http.StatusOK {
		t.Fatalf("session-account auto status=%d body=%s", response.Code, response.Body.String())
	}
	if got := hostPrefix(t, node, session.ID); got != "" {
		t.Fatalf("a session back on the proxy's own pick still sends prefix %q", got)
	}
}

func TestASessionSignedInDirectlyCannotPickAnAccount(t *testing.T) {
	proxy := accountsProxy(t, 0.10, 0.10, nil)
	node, _, _ := limitNodeWith(t, "10", proxyEntry(t, proxy))
	session := startMovable(t, node)
	response := postAction(t, node.handler, map[string]any{"action": "session-account", "sessionId": session.ID, "account": "claude-dev.json"})
	if response.Code != http.StatusConflict || !strings.Contains(response.Body.String(), "account_unroutable") {
		t.Fatalf("session-account status=%d body=%s", response.Code, response.Body.String())
	}
	stopAtLimit(t, node, session, filepath.Join(node.host.Home, ".claude"), "u1", time.Now().Add(-time.Minute))
	if row := node.daemon.limitResumeRow(session.ID); row == nil || row.SwitchTo != nil {
		t.Fatalf("row=%+v, want a stop with no switch offered", row)
	}
	if writes := proxy.Writes(); len(writes) != 0 {
		t.Fatalf("writes=%q", writes)
	}
}

func TestAProxyThatForcesPrefixesKeepsAnUnprefixedAccountOutOfAPin(t *testing.T) {
	proxy := accountsProxy(t, 0.10, 0.10, nil)
	proxy.ForcePrefix.Store(true)
	node, session, _ := proxySession(t, proxy)
	response := postAction(t, node.handler, map[string]any{"action": "session-account", "sessionId": session.ID, "account": "claude-team.json"})
	if response.Code != http.StatusConflict || !strings.Contains(response.Body.String(), "prefix_would_hide_account") {
		t.Fatalf("session-account status=%d body=%s", response.Code, response.Body.String())
	}
	if writes := proxy.Writes(); len(writes) != 0 {
		t.Fatalf("writes=%q", writes)
	}
}

func TestAStoppedSessionIsOfferedAnotherAccountOfItsProxyAndSwitchesInPlace(t *testing.T) {
	proxy := accountsProxy(t, 0.70, 0.10, map[string]string{"claude-dev.json": "dev", "claude-team.json": "team"})
	node, session, pool := proxySession(t, proxy)
	if response := postAction(t, node.handler, map[string]any{"action": "session-account", "sessionId": session.ID, "account": "claude-dev.json"}); response.Code != http.StatusOK {
		t.Fatalf("session-account status=%d body=%s", response.Code, response.Body.String())
	}
	stopAtLimit(t, node, session, pool, "u1", time.Now().Add(-time.Minute))
	row := node.daemon.limitResumeRow(session.ID)
	if row == nil || row.SwitchTo == nil || row.SwitchTo.Account != "claude-team.json" || row.SwitchTo.Label != "team@example.com" {
		t.Fatalf("row=%+v, want team offered", row)
	}
	if response := postAction(t, node.handler, map[string]any{"action": "limit-switch", "sessionId": session.ID}); response.Code != http.StatusOK {
		t.Fatalf("limit-switch status=%d body=%s", response.Code, response.Body.String())
	}
	if state := limitStopState(t, node, session.ID); state != registry.LimitResumeReleased {
		t.Fatalf("a switched session's stop is %s", state)
	}
	if got := hostPrefix(t, node, session.ID); got != "team" {
		t.Fatalf("the switched session sends prefix %q", got)
	}
	if transcriptUnder(pool, session.ID) == "" {
		t.Fatal("the switch moved the session out of its config root")
	}
}

func TestAStoppedSessionSwitchesOnItsOwnOnlyOffAutomatic(t *testing.T) {
	proxy := accountsProxy(t, 0.70, 0.10, map[string]string{"claude-dev.json": "dev", "claude-team.json": "team"})
	node, session, pool := proxySession(t, proxy)
	stopAtLimit(t, node, session, pool, "u1", time.Now().Add(-time.Minute))
	node.daemon.switchStoppedSessions(time.Now())
	if claimed, switching := node.daemon.claimLimitSwitch(session.ID, "u1"); !claimed || switching {
		t.Fatalf("a session on the proxy's own pick was switched: claimed=%v switching=%v", claimed, switching)
	}
	node.daemon.unclaimLimitSwitch(session.ID)

	if err := node.reg.SetSessionAccount(session.ID, &registry.AccountPin{Provider: "claude", Proxy: "shared", Account: "claude-dev.json", Prefix: "dev"}); err != nil {
		t.Fatal(err)
	}
	node.daemon.limitStops.offers.forget()
	node.daemon.switchStoppedSessions(time.Now())
	testkit.Eventually(t, "the switch to team", 30*time.Second, func() bool {
		return limitStopState(t, node, session.ID) == registry.LimitResumeReleased
	})
	if got := hostPrefix(t, node, session.ID); got != "team" {
		t.Fatalf("the switched session sends prefix %q", got)
	}
	if transcriptUnder(pool, session.ID) == "" {
		t.Fatal("the switch moved the session out of its config root")
	}
}

func TestAMoveToARootOffTheProxyLeavesTheAccountBehind(t *testing.T) {
	proxy := accountsProxy(t, 0.10, 0.10, map[string]string{"claude-dev.json": "dev"})
	node, session, _ := proxySession(t, proxy)
	if response := postAction(t, node.handler, map[string]any{"action": "session-account", "sessionId": session.ID, "account": "claude-dev.json"}); response.Code != http.StatusOK {
		t.Fatalf("session-account status=%d body=%s", response.Code, response.Body.String())
	}
	if _, err := node.daemon.moveSessionToRoot(context.Background(), sessionMoveRequest{SessionID: session.ID, Root: "work"}); err != nil {
		t.Fatal(err)
	}
	if pin, err := node.reg.SessionAccount(session.ID); err != nil || pin != nil {
		t.Fatalf("pin=%+v err=%v after a move to a directly signed-in root", pin, err)
	}
	if got := hostPrefix(t, node, session.ID); got != "" {
		t.Fatalf("a session on a directly signed-in root sends prefix %q", got)
	}
}

func TestAMovedSessionKeepsItsAccountOnlyWhereItReachesTheSameProxy(t *testing.T) {
	proxy := accountsProxy(t, 0.10, 0.10, map[string]string{"claude-dev.json": "dev"})
	node, session, _ := proxySession(t, proxy)
	moved := &moveAccount{Pin: registry.AccountPin{Provider: "claude", Proxy: "theirs", Account: "claude-dev.json", Prefix: "dev", Label: "dev@example.com"}, ProxyURL: "http://10.9.9.9:8317"}
	node.daemon.takeMovedAccount(context.Background(), session, moved)
	if pin, err := node.reg.SessionAccount(session.ID); err != nil || pin != nil {
		t.Fatalf("pin=%+v err=%v from a host whose proxy this one does not reach", pin, err)
	}

	moved.ProxyURL = proxy.Server.URL + "/v1"
	node.daemon.takeMovedAccount(context.Background(), session, moved)
	pin, err := node.reg.SessionAccount(session.ID)
	if err != nil || pin == nil || pin.Proxy != "shared" || pin.Prefix != "dev" {
		t.Fatalf("pin=%+v err=%v, want dev under this host's name for the proxy", pin, err)
	}
	if got := hostPrefix(t, node, session.ID); got != "dev" {
		t.Fatalf("the moved session sends prefix %q", got)
	}
}

func TestASessionPinOutranksItsProjectsAccountWhichOutranksAutomatic(t *testing.T) {
	proxy := accountsProxy(t, 0.10, 0.10, map[string]string{"claude-dev.json": "dev", "claude-team.json": "team"})
	node, session, pool := proxySession(t, proxy)
	testkit.Git(t, session.Cwd, "init", "-q")
	testkit.Git(t, session.Cwd, "remote", "add", "origin", "https://github.com/example/storyboard.git")
	settleCatalog(node.daemon)
	project, _, err := node.daemon.recordedProject(session.ID)
	if err != nil || project == nil {
		t.Fatalf("project=%v err=%v", project, err)
	}
	account := func() map[string]any {
		t.Helper()
		view, _ := serveSessionSettings(t, node.daemon, session.ID)["account"].(map[string]any)
		current, _ := view["current"].(map[string]any)
		return current
	}
	if current := account(); current["account"] != nil {
		t.Fatalf("an unpinned session in a project without a default shows %v", current)
	}

	response := postAction(t, node.handler, map[string]any{"action": "project-setting", "projectId": project.ID, "setting": "accounts", "surface": "claude", "value": "claude-team.json"})
	if response.Code != http.StatusOK {
		t.Fatalf("project-setting status=%d body=%s", response.Code, response.Body.String())
	}
	if current := account(); current["account"] != "claude-team.json" || current["source"] != "project" {
		t.Fatalf("with a project default the session shows %v", current)
	}

	response = postAction(t, node.handler, map[string]any{"action": "session-account", "sessionId": session.ID, "account": "claude-dev.json"})
	if response.Code != http.StatusOK {
		t.Fatalf("session-account status=%d body=%s", response.Code, response.Body.String())
	}
	if current := account(); current["account"] != "claude-dev.json" || current["source"] != "session" {
		t.Fatalf("with a session pin the session shows %v", current)
	}

	response = postAction(t, node.handler, map[string]any{"action": "session-account", "sessionId": session.ID, "account": "auto"})
	if response.Code != http.StatusOK {
		t.Fatalf("session-account auto status=%d body=%s", response.Code, response.Body.String())
	}
	if current := account(); current["account"] != nil || current["source"] != "session" || hostPrefix(t, node, session.ID) != "" {
		t.Fatalf("a session pinned to Automatic shows %v and sends prefix %q", current, hostPrefix(t, node, session.ID))
	}

	response = postAction(t, node.handler, map[string]any{"action": "session-account", "sessionId": session.ID, "account": ""})
	if response.Code != http.StatusOK {
		t.Fatalf("session-account follow status=%d body=%s", response.Code, response.Body.String())
	}
	if current := account(); current["account"] != "claude-team.json" || hostPrefix(t, node, session.ID) != "team" {
		t.Fatalf("a session following its project shows %v and sends prefix %q", current, hostPrefix(t, node, session.ID))
	}
	if prefix := node.daemon.claudeLaunch(context.Background(), surface.ClaudeLaunchRequest{SessionID: "new-session", ConfigDir: pool, Cwd: session.Cwd, Start: true}).ModelPrefix; prefix != "team" {
		t.Fatalf("a new session in the project starts on prefix %q", prefix)
	}
}

func TestAStoppedSessionOnItsProjectsAccountSwitchesOnItsOwnAndKeepsItsProject(t *testing.T) {
	proxy := accountsProxy(t, 0.70, 0.10, map[string]string{"claude-dev.json": "dev", "claude-team.json": "team"})
	node, session, pool := proxySession(t, proxy)
	testkit.Git(t, session.Cwd, "init", "-q")
	testkit.Git(t, session.Cwd, "remote", "add", "origin", "https://github.com/example/storyboard.git")
	settleCatalog(node.daemon)
	project, _, err := node.daemon.recordedProject(session.ID)
	if err != nil || project == nil {
		t.Fatalf("project=%v err=%v", project, err)
	}
	if response := postAction(t, node.handler, map[string]any{"action": "project-setting", "projectId": project.ID, "setting": "accounts", "surface": "claude", "value": "claude-dev.json"}); response.Code != http.StatusOK {
		t.Fatalf("project-setting status=%d body=%s", response.Code, response.Body.String())
	}
	stopAtLimit(t, node, session, pool, "u1", time.Now().Add(-time.Minute))
	node.daemon.switchStoppedSessions(time.Now())
	testkit.Eventually(t, "the switch to team", 30*time.Second, func() bool {
		return limitStopState(t, node, session.ID) == registry.LimitResumeReleased
	})
	pin, err := node.reg.SessionAccount(session.ID)
	if err != nil || pin == nil || pin.Account != "claude-team.json" || hostPrefix(t, node, session.ID) != "team" {
		t.Fatalf("pin=%+v err=%v prefix=%q, want the session on team", pin, err, hostPrefix(t, node, session.ID))
	}
	value, err := node.reg.ProjectSettingValue(project.ID, registry.ProjectSettingAccounts)
	if err != nil || !strings.Contains(value, "claude-dev.json") {
		t.Fatalf("the project's account changed to %q (err %v); a session's switch is its own", value, err)
	}
}

func TestAMoveThatWaitedForItsSessionToARootOffTheProxyLeavesTheAccountBehind(t *testing.T) {
	proxy := accountsProxy(t, 0.10, 0.10, map[string]string{"claude-dev.json": "dev"})
	node, session, _ := proxySession(t, proxy)
	if response := postAction(t, node.handler, map[string]any{"action": "session-account", "sessionId": session.ID, "account": "claude-dev.json"}); response.Code != http.StatusOK {
		t.Fatalf("session-account status=%d body=%s", response.Code, response.Body.String())
	}
	startBackgroundTask(t, node, session.ID, 2000)
	if response := node.request(t, http.MethodPost, "/api/v1/session-moves", map[string]any{"sessionId": session.ID, "root": "work"}); response.Code != http.StatusAccepted {
		t.Fatalf("a move of a session with a background task answered %d %s", response.Code, response.Body)
	}
	testkit.Eventually(t, "the move to finish", 30*time.Second, func() bool {
		moves, err := node.reg.SessionMoves(false)
		return err == nil && len(moves) == 2 && moves[0].State == registry.MoveDone && moves[1].State == registry.MoveDone
	})
	if pin, err := node.reg.SessionAccount(session.ID); err != nil || pin != nil {
		t.Fatalf("pin=%+v err=%v after a waiting move to a directly signed-in root", pin, err)
	}
	if got := hostPrefix(t, node, session.ID); got != "" {
		t.Fatalf("a session on a directly signed-in root sends prefix %q", got)
	}
}

func TestASessionOnAProxyWithNoKeySaysWhyItHasNoAccountsToPick(t *testing.T) {
	proxy := accountsProxy(t, 0.10, 0.10, nil)
	node, _, _ := limitNodeWith(t, "10", func(string) string {
		return `{"name":"shared","url":"` + proxy.Server.URL + `"}`
	})
	started := startMovable(t, node)
	if _, err := node.daemon.moveSessionToRoot(context.Background(), sessionMoveRequest{SessionID: started.ID, Root: "pool"}); err != nil {
		t.Fatal(err)
	}
	var account map[string]any
	testkit.Eventually(t, "the proxy's answer", 10*time.Second, func() bool {
		account, _ = serveSessionSettings(t, node.daemon, started.ID)["account"].(map[string]any)
		problem, _ := account["optionsProblem"].(map[string]any)
		return problem != nil && problem["problem"] != "reading"
	})
	problem := account["optionsProblem"].(map[string]any)
	fix, _ := problem["fix"].(string)
	if problem["problem"] != "key_missing" || !strings.Contains(fix, "agenthail proxies key shared") || len(account["options"].([]any)) != 0 {
		t.Fatalf("account=%+v", account)
	}
}
