package codexsurface

import (
	"context"
	"errors"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/agentcard"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/surfacetest"
)

type scriptedCall struct {
	method string
	params map[string]any
}

type scriptedThreadClient struct {
	calls     []scriptedCall
	connected []bool
	versions  []string
	loaded    bool
	active    bool
	goal      string
}

func (c *scriptedThreadClient) Request(_ context.Context, method string, params map[string]any, _ time.Duration) (map[string]any, error) {
	c.calls = append(c.calls, scriptedCall{method: method, params: params})
	switch method {
	case codexThreadStart, codexThreadFork:
		return map[string]any{"result": map[string]any{"thread": map[string]any{"id": "new-thread"}}}, nil
	case "config/read":
		return map[string]any{"result": map[string]any{"config": map[string]any{"developer_instructions": "Answer in French."}}}, nil
	case "thread/loaded/list":
		if c.loaded {
			return map[string]any{"result": map[string]any{"data": []any{"t"}}}, nil
		}
		return map[string]any{"result": map[string]any{"data": []any{}}}, nil
	case "thread/read":
		status := "notLoaded"
		if c.active {
			status = "active"
		} else if c.loaded {
			status = "idle"
		}
		return map[string]any{"result": map[string]any{"thread": map[string]any{"status": map[string]any{"type": status}, "canAcceptDirectInput": c.loaded}}}, nil
	case "thread/goal/get":
		if c.goal == "" {
			return map[string]any{"result": map[string]any{"goal": nil}}, nil
		}
		return map[string]any{"result": map[string]any{"goal": map[string]any{"objective": "ship it", "status": c.goal}}}, nil
	case "mcpServerStatus/list":
		connected := len(c.connected) > 0 && c.connected[0]
		if len(c.connected) > 0 {
			c.connected = c.connected[1:]
		}
		version := ""
		if len(c.versions) > 0 {
			version, c.versions = c.versions[0], c.versions[1:]
		}
		if !connected {
			return map[string]any{"result": map[string]any{"data": []any{}}}, nil
		}
		return map[string]any{"result": map[string]any{"data": []any{map[string]any{"name": surface.MCPServerName, "runtimeStatus": "connected", "serverInfo": map[string]any{"name": "agenthail", "version": version}}}}}, nil
	}
	return map[string]any{"result": map[string]any{}}, nil
}

func (c *scriptedThreadClient) Close() error { return nil }

func (c *scriptedThreadClient) methods() []string {
	methods := []string{}
	for _, call := range c.calls {
		methods = append(methods, call.method)
	}
	return methods
}

func bearerOf(params map[string]any) string {
	config, _ := params["config"].(map[string]any)
	servers, _ := config["mcp_servers"].(map[string]any)
	server, _ := servers[surface.MCPServerName].(map[string]any)
	headers, _ := server["http_headers"].(map[string]any)
	value, _ := headers["Authorization"].(string)
	return value
}

func TestStartAndForkCarryAPendingCredential(t *testing.T) {
	for _, method := range []string{codexThreadStart, codexThreadFork} {
		credentials := &surfacetest.FakeCredentials{}
		c := &Codex{}
		c.SetMCPCredentials(credentials)
		client := &scriptedThreadClient{}
		_, err := c.codexThreadRequest(context.Background(), client, method, nil, map[string]any{"cwd": "/w"})
		if err != nil || !slices.Equal(client.methods(), []string{"config/read", method}) {
			t.Fatalf("%s: err=%v calls=%v", method, err, client.methods())
		}
		if client.calls[0].params["cwd"] != "/w" {
			t.Fatalf("%s: read the person's instructions for %v, not the thread's folder", method, client.calls[0].params)
		}
		open := client.calls[1].params
		if bearerOf(open) != "Bearer ahs_pending" || open["cwd"] != "/w" {
			t.Fatalf("%s: the call did not carry the pending bearer and its own params", method)
		}
		if instructions, _ := open["developerInstructions"].(string); !strings.HasPrefix(instructions, "Answer in French.\n\n") || !strings.Contains(instructions, agentcard.CodexGuide()) {
			t.Fatalf("%s: developerInstructions %q, want the person's own followed by the Agenthail guide", method, instructions)
		}
		config, _ := open["config"].(map[string]any)
		servers, _ := config["mcp_servers"].(map[string]any)
		if server, _ := servers[surface.MCPServerName].(map[string]any); server["default_tools_approval_mode"] != "approve" {
			t.Fatalf("%s: the agenthail tools would wait for approval", method)
		}
		if len(credentials.Claims) != 1 || credentials.Claims[0] != "ref-1=new-thread" {
			t.Fatalf("%s: claims=%v", method, credentials.Claims)
		}
	}
}

func TestResumeCarriesTheLiveTokenTheDaemonHolds(t *testing.T) {
	credentials := &surfacetest.FakeCredentials{LiveTokens: map[string]string{"t": "ahs_live"}}
	c := &Codex{}
	c.SetMCPCredentials(credentials)
	client := &scriptedThreadClient{}
	if _, err := c.codexThreadRequest(context.Background(), client, codexThreadResume, &surface.Session{ID: "t"}, map[string]any{"threadId": "t"}); err != nil {
		t.Fatal(err)
	}
	if got := client.methods(); !slices.Equal(got, []string{"thread/loaded/list", "config/read", codexThreadResume}) || bearerOf(client.calls[2].params) != "Bearer ahs_live" {
		t.Fatalf("calls=%v", got)
	}
}

func TestALoadedThreadIsJoinedWithoutItsOverrides(t *testing.T) {
	credentials := &surfacetest.FakeCredentials{LiveTokens: map[string]string{"t": "ahs_live"}}
	c := &Codex{}
	c.SetMCPCredentials(credentials)
	store := newMemoryCodexConfig()
	if _, err := store.SetCodexConfigOverride("t", codexCompactLimit, 100000); err != nil {
		t.Fatal(err)
	}
	c.SetCodexConfigStore(store)
	client := &scriptedThreadClient{connected: []bool{true}, loaded: true}
	if _, err := c.codexThreadRequest(context.Background(), client, codexThreadResume, &surface.Session{ID: "t"}, map[string]any{"threadId": "t", "excludeTurns": true, "cwd": "/w", "model": "m"}); err != nil {
		t.Fatal(err)
	}
	want := []string{"thread/loaded/list", codexThreadResume, "mcpServerStatus/list"}
	if got := client.methods(); !slices.Equal(got, want) {
		t.Fatalf("calls=%v", got)
	}
	if params := client.calls[1].params; len(params) != 2 || params["threadId"] != "t" || params["excludeTurns"] != true {
		t.Fatalf("a loaded thread was resumed with %v", params)
	}
}

func TestResumeWithoutATokenLeavesAConnectedThreadAlone(t *testing.T) {
	credentials := &surfacetest.FakeCredentials{}
	c := &Codex{}
	c.SetMCPCredentials(credentials)
	client := &scriptedThreadClient{connected: []bool{true}}
	if _, err := c.codexThreadRequest(context.Background(), client, codexThreadResume, &surface.Session{ID: "t"}, map[string]any{"threadId": "t"}); err != nil {
		t.Fatal(err)
	}
	if credentials.Rotations != 0 || bearerOf(client.calls[1].params) != "" {
		t.Fatalf("rotations=%d calls=%v", credentials.Rotations, client.methods())
	}
}

func TestAThreadThatUnloadedBeforeResumeIsReattachedWithARotatedToken(t *testing.T) {
	credentials := &surfacetest.FakeCredentials{}
	c := &Codex{}
	c.SetMCPCredentials(credentials)
	client := &scriptedThreadClient{connected: []bool{false, true}}
	if _, err := c.codexThreadRequest(context.Background(), client, codexThreadResume, &surface.Session{ID: "t"}, map[string]any{"threadId": "t"}); err != nil {
		t.Fatal(err)
	}
	want := []string{"thread/loaded/list", codexThreadResume, "mcpServerStatus/list", "thread/read", "thread/unsubscribe", "config/read", codexThreadResume, "mcpServerStatus/list"}
	got := client.methods()
	if len(got) != len(want) {
		t.Fatalf("calls=%v", got)
	}
	for index := range want {
		if got[index] != want[index] {
			t.Fatalf("calls=%v", got)
		}
	}
	if credentials.Rotations != 1 || bearerOf(client.calls[6].params) != "Bearer ahs_rotated" || len(credentials.UnattachedErrors) != 0 {
		t.Fatalf("rotations=%d unattached=%v, the re-attach did not carry the rotated bearer", credentials.Rotations, credentials.UnattachedErrors)
	}
}

func TestALoadedThreadWhoseCredentialPassedItsLimitIsReloadedWithANewToken(t *testing.T) {
	credentials := &surfacetest.FakeCredentials{Expired: true}
	c := &Codex{}
	c.SetMCPCredentials(credentials)
	client := &scriptedThreadClient{connected: []bool{true}, loaded: true}
	if _, err := c.codexThreadRequest(context.Background(), client, codexThreadResume, &surface.Session{ID: "t"}, map[string]any{"threadId": "t"}); err != nil {
		t.Fatal(err)
	}
	want := []string{"thread/loaded/list", codexThreadResume, "thread/read", "thread/turns/list", "thread/unsubscribe", "config/read", codexThreadResume, "mcpServerStatus/list"}
	if got := client.methods(); !slices.Equal(got, want) {
		t.Fatalf("calls=%v", got)
	}
	if credentials.Rotations != 1 || bearerOf(client.calls[6].params) != "Bearer ahs_rotated" || len(credentials.UnattachedErrors) != 0 {
		t.Fatalf("rotations=%d unattached=%v, the expired token stayed attached", credentials.Rotations, credentials.UnattachedErrors)
	}
}

func TestAThreadWithATurnRunningIsNotReloadedForItsCredential(t *testing.T) {
	credentials := &surfacetest.FakeCredentials{Expired: true}
	c := &Codex{}
	c.SetMCPCredentials(credentials)
	client := &scriptedThreadClient{loaded: true, active: true}
	if _, err := c.codexThreadRequest(context.Background(), client, codexThreadResume, &surface.Session{ID: "t"}, map[string]any{"threadId": "t"}); err != nil {
		t.Fatal(err)
	}
	want := []string{"thread/loaded/list", codexThreadResume, "thread/read"}
	if got := client.methods(); !slices.Equal(got, want) {
		t.Fatalf("calls=%v", got)
	}
	if credentials.Rotations != 0 || len(credentials.UnattachedErrors) != 1 {
		t.Fatalf("rotations=%d unattached=%v", credentials.Rotations, credentials.UnattachedErrors)
	}
}

func TestAReattachThatCannotTakeIsReported(t *testing.T) {
	credentials := &surfacetest.FakeCredentials{}
	c := &Codex{}
	c.SetMCPCredentials(credentials)
	client := &scriptedThreadClient{connected: []bool{false, false}}
	if _, err := c.codexThreadRequest(context.Background(), client, codexThreadResume, &surface.Session{ID: "t"}, map[string]any{"threadId": "t"}); err != nil {
		t.Fatal(err)
	}
	if len(credentials.UnattachedErrors) != 1 || credentials.Rotations != 1 {
		t.Fatalf("unattached=%v rotations=%d", credentials.UnattachedErrors, credentials.Rotations)
	}
}

func TestADaemonWithoutCredentialsStartsAThreadBareAndReportsItAndNoOtherProcessStartsOne(t *testing.T) {
	client := &scriptedThreadClient{}
	var unattached []string
	daemon := &Codex{}
	daemon.OpensConversations(func(id string, _ error) { unattached = append(unattached, id) })
	if _, err := daemon.codexThreadRequest(context.Background(), client, codexThreadStart, nil, map[string]any{"cwd": "/w"}); err != nil || len(client.calls) != 1 || bearerOf(client.calls[0].params) != "" {
		t.Fatalf("err=%v calls=%v, want one start without a bearer", err, client.calls)
	}
	if len(unattached) != 1 || unattached[0] != "new-thread" {
		t.Fatalf("unattached=%v, want the new thread reported", unattached)
	}
	other := &scriptedThreadClient{}
	if _, err := (&Codex{}).codexThreadRequest(context.Background(), other, codexThreadStart, nil, map[string]any{"cwd": "/w"}); !errors.Is(err, surface.ErrOpenIsTheDaemons) || len(other.calls) != 0 {
		t.Fatalf("err=%v calls=%v, want the start refused before Codex is asked", err, other.calls)
	}
}

func (c *scriptedThreadClient) resumedWith(bearer string) bool {
	return slices.ContainsFunc(c.calls, func(call scriptedCall) bool {
		return call.method == codexThreadResume && bearerOf(call.params) == bearer
	})
}

func TestALoadedThreadWithToolsFromAnEarlierVersionIsReloadedOnceBeforeItsNextTurn(t *testing.T) {
	credentials := &surfacetest.FakeCredentials{Version: "v0.2.209"}
	c := &Codex{}
	c.SetMCPCredentials(credentials)
	client := &scriptedThreadClient{loaded: true, connected: []bool{true, true}, versions: []string{"v0.2.208", "v0.2.209"}}
	session := &surface.Session{ID: "t"}
	c.refreshTools(context.Background(), client, session)
	if !client.resumedWith("Bearer ahs_rotated") || credentials.Rotations != 1 || len(credentials.UnattachedErrors) != 0 {
		t.Fatalf("calls=%v rotations=%d unattached=%v: the thread kept the earlier version's tools", client.methods(), credentials.Rotations, credentials.UnattachedErrors)
	}
	client.calls = nil
	c.refreshTools(context.Background(), client, session)
	if client.resumedWith("Bearer ahs_rotated") || credentials.Rotations != 1 {
		t.Fatalf("the next turn after the reload reloaded again: calls=%v", client.methods())
	}
}

func TestAThreadWithToolsFromAnEarlierVersionIsReloadedOnlyWhenNoTurnRunsOrCanStart(t *testing.T) {
	for _, held := range []struct {
		name string
		hold func(*scriptedThreadClient)
	}{
		{"a turn running", func(c *scriptedThreadClient) { c.active = true }},
		{"an active goal", func(c *scriptedThreadClient) { c.goal = surface.GoalStatusActive }},
	} {
		t.Run(held.name, func(t *testing.T) {
			credentials := &surfacetest.FakeCredentials{Version: "v0.2.209"}
			c := &Codex{}
			c.SetMCPCredentials(credentials)
			client := &scriptedThreadClient{loaded: true, connected: []bool{true}, versions: []string{"v0.2.208"}}
			held.hold(client)
			session := &surface.Session{ID: "t"}
			c.refreshTools(context.Background(), client, session)
			if slices.Contains(client.methods(), codexThreadResume) || credentials.Rotations != 0 || len(credentials.UnattachedErrors) != 1 {
				t.Fatalf("with %s: calls=%v rotations=%d unattached=%v", held.name, client.methods(), credentials.Rotations, credentials.UnattachedErrors)
			}

			client.active, client.goal, client.calls = false, surface.GoalStatusPaused, nil
			client.connected, client.versions = []bool{true, true}, []string{"v0.2.208", "v0.2.209"}
			c.refreshTools(context.Background(), client, session)
			if !client.resumedWith("Bearer ahs_rotated") || credentials.Rotations != 1 {
				t.Fatalf("once idle: calls=%v rotations=%d, the thread was not reloaded before its next turn", client.methods(), credentials.Rotations)
			}
		})
	}
}

func TestALoadedThreadWithCurrentToolsIsNotReloaded(t *testing.T) {
	credentials := &surfacetest.FakeCredentials{Version: "v0.2.209"}
	c := &Codex{}
	c.SetMCPCredentials(credentials)
	client := &scriptedThreadClient{loaded: true, connected: []bool{true}, versions: []string{"v0.2.209"}}
	c.refreshTools(context.Background(), client, &surface.Session{ID: "t"})
	if slices.Contains(client.methods(), codexThreadResume) || credentials.Rotations != 0 {
		t.Fatalf("a thread whose tools are current was reloaded: calls=%v rotations=%d", client.methods(), credentials.Rotations)
	}
}

func TestACompactWindowChangeIsRefusedWhileTheThreadsGoalIsActive(t *testing.T) {
	c := &Codex{}
	c.SetMCPCredentials(&surfacetest.FakeCredentials{})
	client := &scriptedThreadClient{loaded: true, goal: surface.GoalStatusActive, connected: []bool{true}}
	undone := false
	err := c.reloadThread(context.Background(), client, &surface.Session{ID: "t"}, func() error { undone = true; return nil })
	if !errors.Is(err, surface.ErrInvalidTurnSetting) || !strings.Contains(err.Error(), "goal is active") || !undone || slices.Contains(client.methods(), codexThreadResume) {
		t.Fatalf("with the goal active: err=%v undone=%v calls=%v", err, undone, client.methods())
	}

	client.goal, client.calls, undone = surface.GoalStatusPaused, nil, false
	if err := c.reloadThread(context.Background(), client, &surface.Session{ID: "t"}, func() error { undone = true; return nil }); err != nil || undone || !slices.Contains(client.methods(), codexThreadResume) {
		t.Fatalf("with the goal paused: err=%v undone=%v calls=%v", err, undone, client.methods())
	}
}
