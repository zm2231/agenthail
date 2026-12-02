package codexsurface

import (
	"context"
	"errors"
	"fmt"
	"slices"
	"strings"

	"github.com/zm2231/agenthail/internal/agentcard"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/transcript"
)

const (
	codexThreadStart  = "thread/start"
	codexThreadResume = "thread/resume"
	codexThreadFork   = "thread/fork"
)

func mcpServerConfig(url, token string) map[string]any {
	return map[string]any{"mcp_servers": map[string]any{
		surface.MCPServerName: map[string]any{
			"url": url, "http_headers": map[string]any{"Authorization": "Bearer " + token}, "tool_timeout_sec": surface.MCPToolTimeoutSec,
			"default_tools_approval_mode": "approve",
		},
		CodexRelayServerName: codexRelayDisabled(),
	}}
}

// withAgenthail gives an open its agenthail server and the Agenthail guide.
// developerInstructions replaces the person's own developer_instructions
// for the thread, so theirs, or the caller's, come first.
func withAgenthail(ctx context.Context, client codexClient, session *surface.Session, params map[string]any, url, token string) (map[string]any, error) {
	params = withConfig(params, mcpServerConfig(url, token))
	own, _ := params["developerInstructions"].(string)
	if own == "" {
		var err error
		if own, err = personsDeveloperInstructions(ctx, client, session, params); err != nil {
			return nil, err
		}
	}
	instructions := agentcard.CodexGuide()
	if own = strings.TrimSpace(own); own != "" {
		instructions = own + "\n\n" + instructions
	}
	params["developerInstructions"] = instructions
	return params, nil
}

func personsDeveloperInstructions(ctx context.Context, client codexClient, session *surface.Session, params map[string]any) (string, error) {
	read := map[string]any{}
	if cwd, _ := params["cwd"].(string); cwd != "" {
		read["cwd"] = cwd
	} else if session != nil && session.Cwd != "" {
		read["cwd"] = session.Cwd
	}
	response, err := client.Request(ctx, "config/read", read, codexAppServerWait)
	if err != nil {
		return "", fmt.Errorf("read the person's developer instructions: %w", err)
	}
	result, _ := response["result"].(map[string]any)
	config, _ := result["config"].(map[string]any)
	return transcript.String(config, "developer_instructions"), nil
}

// The only sender of thread/start|resume|fork; a new thread's token is minted unbound and claimed once Codex returns its id.
func (c *Codex) codexThreadRequest(ctx context.Context, client codexClient, method string, session *surface.Session, params map[string]any) (map[string]any, error) {
	if method == codexThreadResume {
		threadID, _ := params["threadId"].(string)
		defer c.subscriptions.shared(threadID)()
		return c.resumeFollower(ctx, client, session, params)
	}
	credentials, err := c.Opening()
	if err != nil {
		return nil, err
	}
	if credentials == nil {
		response, err := client.Request(ctx, method, params, codexAppServerWait)
		if err == nil {
			result, _ := response["result"].(map[string]any)
			thread, _ := result["thread"].(map[string]any)
			c.OpenedWithoutMCP(transcript.String(thread, "id"), surface.ErrMCPServerNotRunning)
		}
		return response, err
	}
	switch method {
	case codexThreadStart, codexThreadFork:
		token, ref, err := credentials.Pending(ctx)
		if err != nil {
			return nil, fmt.Errorf("issue the new thread's credential: %w", err)
		}
		params, err := withAgenthail(ctx, client, session, params, credentials.URL(), token)
		if err != nil {
			return nil, err
		}
		response, err := client.Request(ctx, method, params, codexAppServerWait)
		if err != nil {
			return response, err
		}
		result, _ := response["result"].(map[string]any)
		thread, _ := result["thread"].(map[string]any)
		if id := transcript.String(thread, "id"); id != "" {
			if err := credentials.Claim(ref, id); err != nil {
				credentials.Unattached(id, fmt.Errorf("claim the new thread's credential: %w", err))
			}
		}
		return response, nil
	}
	return nil, fmt.Errorf("codexThreadRequest does not send %s", method)
}

// The caller holds the thread's subscription gate.
func (c *Codex) resumeFollower(ctx context.Context, client codexClient, session *surface.Session, params map[string]any) (map[string]any, error) {
	threadID, _ := params["threadId"].(string)
	response, err := c.joinOrResumeThread(ctx, client, session, params)
	if err == nil {
		c.subscriptions.add(threadID, client)
	}
	return response, err
}

// Codex rebuilds a loaded thread that no client subscribes to when a resume's
// overrides differ from its config, and the rebuild aborts a turn that is just
// starting. So a resume of a thread this app-server already has loaded joins
// it with no overrides; only a cold load carries them.
func (c *Codex) joinOrResumeThread(ctx context.Context, client codexClient, session *surface.Session, params map[string]any) (map[string]any, error) {
	threadID, _ := params["threadId"].(string)
	loaded, err := c.loadedThreadIDs(ctx, client, 0)
	if err != nil {
		return nil, fmt.Errorf("thread/loaded/list: %w", err)
	}
	if !slices.Contains(loaded, threadID) {
		return c.resumeThread(ctx, client, session, params)
	}
	join := map[string]any{"threadId": threadID}
	if exclude, ok := params["excludeTurns"]; ok {
		join["excludeTurns"] = exclude
	}
	credentials := c.Credentials()
	if credentials == nil {
		return client.Request(ctx, codexThreadResume, join, codexAppServerWait)
	}
	reload, err := c.withOverrides(session, params)
	if err != nil {
		return nil, err
	}
	return c.resumeKeepingMCP(ctx, client, credentials, session, join, reload)
}

func (c *Codex) resumeThread(ctx context.Context, client codexClient, session *surface.Session, params map[string]any) (map[string]any, error) {
	credentials, err := c.Opening()
	if err != nil {
		return nil, err
	}
	params, err = c.withOverrides(session, params)
	if err != nil {
		return nil, err
	}
	if credentials != nil {
		return c.resumeWithCredential(ctx, client, credentials, session, params)
	}
	response, err := client.Request(ctx, codexThreadResume, params, codexAppServerWait)
	if err == nil {
		c.OpenedWithoutMCP(session.ID, surface.ErrMCPServerNotRunning)
	}
	return response, err
}

func (c *Codex) withOverrides(session *surface.Session, params map[string]any) (map[string]any, error) {
	store := c.codexConfigStore()
	if store == nil || session == nil || session.ID == "" {
		return params, nil
	}
	overrides, err := store.CodexConfigOverrides(session.ID)
	if err != nil {
		return nil, fmt.Errorf("read the thread's config overrides: %w", err)
	}
	return withConfig(params, overrides), nil
}

// A loaded thread ignores a resume's config, so only a reload replaces a token it holds.
func (c *Codex) resumeWithCredential(ctx context.Context, client codexClient, credentials surface.MCPCredentials, session *surface.Session, params map[string]any) (map[string]any, error) {
	if token, ok := credentials.Live(session.ID); ok {
		params, err := withAgenthail(ctx, client, session, params, credentials.URL(), token)
		if err != nil {
			return nil, err
		}
		return client.Request(ctx, codexThreadResume, params, codexAppServerWait)
	}
	return c.resumeKeepingMCP(ctx, client, credentials, session, params, params)
}

// resumeKeepingMCP sends params, then reloads the thread with reload and a
// fresh credential when its agenthail MCP server is not connected.
func (c *Codex) resumeKeepingMCP(ctx context.Context, client codexClient, credentials surface.MCPCredentials, session *surface.Session, params, reload map[string]any) (map[string]any, error) {
	response, err := client.Request(ctx, codexThreadResume, params, codexAppServerWait)
	if err != nil {
		return response, err
	}
	if credentials.Current(session.ID) {
		server, err := codexMCPServer(ctx, client, session.ID)
		if err != nil {
			credentials.Unattached(session.ID, fmt.Errorf("read the thread's MCP status: %w", err))
			return response, nil
		}
		if server.connected {
			return response, nil
		}
	}
	if reattached, err := c.reattachMCP(ctx, client, credentials, session.ID, reload); err != nil {
		credentials.Unattached(session.ID, err)
	} else {
		response = reattached
	}
	return response, nil
}

// refreshTools reloads an idle loaded thread whose agenthail tools are stale
// just before the daemon starts its next turn. The caller holds the thread's
// write lock, so no daemon turn starts during the reload.
func (c *Codex) refreshTools(ctx context.Context, client codexClient, sess *surface.Session) {
	if !c.toolsStale(ctx, client, sess.ID) {
		return
	}
	if err := c.reloadTools(ctx, client, sess); err != nil {
		c.Credentials().Unattached(sess.ID, fmt.Errorf("the thread keeps its earlier agenthail tools for now: %w", err))
	}
}

// reloadTools reloads a thread with a fresh credential and its own overrides.
// A reload aborts a turn that starts during it, so it refuses while a turn is
// starting or running, and while the thread's goal is active, since Codex
// starts an active goal's next turn on its own.
func (c *Codex) reloadTools(ctx context.Context, client codexClient, sess *surface.Session) error {
	credentials := c.Credentials()
	if credentials == nil {
		return nil
	}
	if busy, err := c.turnInFlight(ctx, client, sess.ID); err != nil || busy {
		if err == nil {
			err = errors.New("a turn is starting or running")
		}
		return err
	}
	if active, err := codexGoalActive(ctx, client, sess.ID); err != nil || active {
		if err == nil {
			err = errors.New("its goal is active, so Codex may start the goal's next turn at any moment")
		}
		return err
	}
	params, err := c.withOverrides(sess, codexResumeParams(sess))
	if err != nil {
		return err
	}
	release := c.subscriptions.exclusive(sess.ID)
	defer release()
	dropped := c.dropFollowers(ctx, client, sess.ID)
	defer c.restoreFollowers(ctx, dropped, sess.ID)
	if _, err := c.reattachMCP(ctx, client, credentials, sess.ID, params); err != nil {
		return err
	}
	c.toolsCurrent.Store(sess.ID, credentials.ServerVersion())
	return nil
}

func codexGoalActive(ctx context.Context, client codexClient, threadID string) (bool, error) {
	response, err := client.Request(ctx, "thread/goal/get", map[string]any{"threadId": threadID}, codexAppServerWait)
	if err != nil {
		return false, fmt.Errorf("thread/goal/get: %w", err)
	}
	result, _ := response["result"].(map[string]any)
	goal, _ := result["goal"].(map[string]any)
	return transcript.String(goal, "status") == surface.GoalStatusActive, nil
}

// toolsStale is whether a loaded thread's agenthail server is connected with
// tool definitions from another version than the one running now. Codex
// keeps a server's tools until the thread is reloaded, so a thread loaded
// through an update keeps the old ones until it is reloaded while idle.
func (c *Codex) toolsStale(ctx context.Context, client codexClient, threadID string) bool {
	credentials := c.Credentials()
	if credentials == nil {
		return false
	}
	if checked, _ := c.toolsCurrent.Load(threadID); checked == credentials.ServerVersion() {
		return false
	}
	server, err := codexMCPServer(ctx, client, threadID)
	if err != nil || !server.connected {
		return false
	}
	if server.current(credentials) {
		c.toolsCurrent.Store(threadID, credentials.ServerVersion())
		return false
	}
	return true
}

func (c *Codex) mcpCurrent(threadID string) bool {
	credentials := c.Credentials()
	return credentials == nil || credentials.Current(threadID)
}

func (c *Codex) reattachMCP(ctx context.Context, client codexClient, credentials surface.MCPCredentials, threadID string, params map[string]any) (map[string]any, error) {
	if busy, err := c.turnInFlight(ctx, client, threadID); err != nil {
		return nil, fmt.Errorf("check for a running turn before reloading: %w", err)
	} else if busy {
		return nil, errors.New("a turn is starting or running, so the thread is not reloaded; the server attaches at a resume once the thread is idle")
	}
	token, err := credentials.Rotate(threadID)
	if err != nil {
		return nil, fmt.Errorf("rotate the credential: %w", err)
	}
	if _, err := client.Request(ctx, "thread/unsubscribe", map[string]any{"threadId": threadID}, codexAppServerWait); err != nil {
		return nil, fmt.Errorf("thread/unsubscribe: %w", err)
	}
	params, err = withAgenthail(ctx, client, &surface.Session{ID: threadID}, params, credentials.URL(), token)
	if err != nil {
		return nil, err
	}
	response, err := client.Request(ctx, codexThreadResume, params, codexAppServerWait)
	if err != nil {
		return nil, fmt.Errorf("thread/resume with the credential: %w", err)
	}
	server, err := codexMCPServer(ctx, client, threadID)
	if err != nil {
		return response, fmt.Errorf("read the thread's MCP status: %w", err)
	}
	if !server.connected {
		return response, fmt.Errorf("another client keeps the thread loaded without the agenthail MCP server; it attaches at the thread's next load")
	}
	if !server.current(credentials) {
		return response, fmt.Errorf("another client keeps the thread loaded with the agenthail tools of %s, not %s; they update at the thread's next load", server.version, credentials.ServerVersion())
	}
	return response, nil
}

type codexMCPStatus struct {
	connected bool
	version   string
}

func (s codexMCPStatus) current(credentials surface.MCPCredentials) bool {
	want := credentials.ServerVersion()
	return s.connected && (want == "" || s.version == want)
}

func codexMCPServer(ctx context.Context, client codexClient, threadID string) (codexMCPStatus, error) {
	response, err := client.Request(ctx, "mcpServerStatus/list", map[string]any{"threadId": threadID, "serverName": surface.MCPServerName, "detail": "toolsAndAuthOnly"}, codexAppServerWait)
	if err != nil {
		return codexMCPStatus{}, err
	}
	result, _ := response["result"].(map[string]any)
	servers, _ := result["data"].([]any)
	for _, server := range servers {
		entry, _ := server.(map[string]any)
		if transcript.String(entry, "name") == surface.MCPServerName && transcript.String(entry, "runtimeStatus") == "connected" {
			info, _ := entry["serverInfo"].(map[string]any)
			return codexMCPStatus{connected: true, version: transcript.String(info, "version")}, nil
		}
	}
	return codexMCPStatus{}, nil
}
