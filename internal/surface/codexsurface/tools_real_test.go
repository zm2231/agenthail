package codexsurface

import (
	"context"
	"net/http"
	"net/http/httptest"
	"sync/atomic"
	"testing"

	"github.com/modelcontextprotocol/go-sdk/mcp"
	"github.com/tidwall/gjson"
	"github.com/zm2231/agenthail/internal/surface"
)

type versionedAgenthail struct {
	version atomic.Value
	url     string
}

func startVersionedAgenthail(t *testing.T, version string) *versionedAgenthail {
	t.Helper()
	agenthail := &versionedAgenthail{}
	agenthail.version.Store(version)
	handler := mcp.NewStreamableHTTPHandler(func(*http.Request) *mcp.Server {
		server := mcp.NewServer(&mcp.Implementation{Name: "agenthail", Version: agenthail.version.Load().(string)}, nil)
		mcp.AddTool(server, &mcp.Tool{Name: "agenthail_whoami"}, func(context.Context, *mcp.CallToolRequest, struct{}) (*mcp.CallToolResult, any, error) {
			return &mcp.CallToolResult{}, nil, nil
		})
		return server
	}, &mcp.StreamableHTTPOptions{Stateless: true, JSONResponse: true})
	server := httptest.NewServer(handler)
	t.Cleanup(server.Close)
	agenthail.url = server.URL
	return agenthail
}

type versionedCredentials struct {
	everyThreadLive
	url     string
	version atomic.Value
}

func (c *versionedCredentials) URL() string { return c.url }

func (c *versionedCredentials) ServerVersion() string { return c.version.Load().(string) }

func TestAThreadLoadedThroughAnUpdateGetsTheNewToolsBeforeItsNextTurnAndNeverDuringOne(t *testing.T) {
	codex, follower := followingRuntime(t)
	agenthail := startVersionedAgenthail(t, "v0.2.208")
	credentials := &versionedCredentials{url: agenthail.url}
	credentials.version.Store("v0.2.208")
	codex.SetMCPCredentials(credentials)
	ctx := context.Background()
	toolsVersion := func(threadID string) string {
		t.Helper()
		response, err := follower.Request(ctx, "mcpServerStatus/list", map[string]any{"threadId": threadID, "serverName": surface.MCPServerName, "detail": "toolsAndAuthOnly"}, codexAppServerWait)
		if err != nil {
			t.Fatal(err)
		}
		return gjson.Get(codexJSON(response), `result.data.#(name=="`+surface.MCPServerName+`").serverInfo.version`).String()
	}

	session, sent, err := codex.StartSession(ctx, surface.SessionStartOptions{Message: "first", Cwd: t.TempDir()})
	if err != nil {
		t.Fatal(err)
	}
	if end := rolloutTurnEnd(t, session.ID, sent.UUID); end != "task_complete" {
		t.Fatalf("the first turn ended with %s", end)
	}
	awaitNoActiveTurn(t, codex, follower, session.ID)
	if !codex.subscribeManagedThread(ctx, follower, session.ID) {
		t.Fatal("Agenthail did not follow the thread")
	}
	if got := toolsVersion(session.ID); got != "v0.2.208" {
		t.Fatalf("the thread started with the tools of %q", got)
	}

	session.Status = surface.StatusIdle
	if sent, err = codex.Send(ctx, session, "second"); err != nil || !sent.Accepted {
		t.Fatalf("send to the idle thread: %+v %v", sent, err)
	}
	agenthail.version.Store("v0.2.209")
	credentials.version.Store("v0.2.209")
	if during, err := codex.Send(ctx, session, "during"); err != nil || during.Accepted {
		t.Fatalf("a send while the turn runs: %+v %v", during, err)
	}
	if end := rolloutTurnEnd(t, session.ID, sent.UUID); end != "task_complete" {
		t.Fatalf("the turn running through the update ended with %s", end)
	}
	if got := toolsVersion(session.ID); got != "v0.2.208" {
		t.Fatalf("the thread was reloaded during a turn: its tools are %q", got)
	}

	awaitNoActiveTurn(t, codex, follower, session.ID)
	if sent, err = codex.Send(ctx, session, "third"); err != nil || !sent.Accepted {
		t.Fatalf("send after the update: %+v %v", sent, err)
	}
	if got := toolsVersion(session.ID); got != "v0.2.209" {
		t.Fatalf("the next turn after the update started with the tools of %q, unattached=%v", got, credentials.UnattachedErrors)
	}
	if end := rolloutTurnEnd(t, session.ID, sent.UUID); end != "task_complete" {
		t.Fatalf("the turn after the reload ended with %s", end)
	}
}
