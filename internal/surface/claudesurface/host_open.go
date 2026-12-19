package claudesurface

import (
	"cmp"
	"context"
	"errors"
	"fmt"
	"log"
	"time"

	"github.com/zm2231/agenthail/internal/claudehost"
	"github.com/zm2231/agenthail/internal/surface"
)

// The only caller of the host's open: every conversation it opens, except a sandboxed checker, carries its agenthail credential.
func (c *Claude) hostOpen(ctx context.Context, request claudehost.OpenRequest) (opened claudehost.Session, err error) {
	defer func() {
		if err == nil && request.ModelPrefix != opened.ModelPrefix {
			log.Printf("Claude conversation %s opened on its proxy's own pick, not the account with prefix %q: %s", opened.SessionID, request.ModelPrefix, cmp.Or(opened.ModelPrefixError, "the Claude host predates per-session accounts"))
		}
	}()
	if request.Checker != nil {
		return c.host.client.Open(ctx, request)
	}
	credentials, err := c.Opening()
	if err != nil {
		return claudehost.Session{}, err
	}
	id := request.Resume
	if id == "" {
		id = request.SessionID
	}
	launch := c.Launch(ctx, surface.ClaudeLaunchRequest{SessionID: id, ConfigDir: request.ConfigDir, Cwd: request.Cwd, Start: request.Resume == ""})
	request.Env, request.ModelPrefix = launch.Env, launch.ModelPrefix
	if credentials == nil {
		c.OpenedWithoutMCP(id, surface.ErrMCPServerNotRunning)
		return c.host.client.Open(ctx, request)
	}
	token, err := claudeHostToken(ctx, credentials, id, request.Resume != "")
	if err != nil {
		credentials.Unattached(id, err)
		opened, err = c.host.client.Open(ctx, request)
		if err == nil {
			c.retryMCP(opened.SessionID)
		}
		return opened, err
	}
	request.MCP = &claudehost.MCPServer{URL: credentials.URL(), Token: token}
	opened, err = c.host.client.Open(ctx, request)
	if err == nil && opened.MCPError != "" {
		credentials.Unattached(id, errors.New(opened.MCPError))
		c.retryMCP(opened.SessionID)
	}
	return opened, err
}

func claudeHostToken(ctx context.Context, credentials surface.MCPCredentials, id string, resume bool) (string, error) {
	if id == "" {
		return "", errors.New("the conversation has no id before it opens")
	}
	if resume {
		if token, ok := credentials.Live(id); ok {
			return token, nil
		}
		if token, err := credentials.Rotate(id); err == nil {
			return token, nil
		}
	}
	token, ref, err := credentials.Pending(ctx)
	if err != nil {
		return "", fmt.Errorf("issue the conversation's credential: %w", err)
	}
	if err := credentials.Claim(ref, id); err != nil {
		return "", fmt.Errorf("claim the conversation's credential: %w", err)
	}
	return token, nil
}

var (
	claudeMCPRetryWait     = time.Second
	claudeMCPRetryAttempts = 10
)

// retryMCP attaches the agenthail MCP server again to a conversation the host
// opened without it, while the host still holds the conversation. Claude
// drops a server that refused it and never asks again, so without this the
// session runs on with no agenthail tools.
func (c *Claude) retryMCP(id string) {
	if id == "" || !c.startMCPRetry(id) {
		return
	}
	go func() {
		defer c.endMCPRetry(id)
		wait := claudeMCPRetryWait
		var err error
		for range claudeMCPRetryAttempts {
			time.Sleep(wait)
			var stop bool
			if stop, err = c.reattachMCP(id); stop {
				return
			}
			wait = min(wait*2, 30*claudeMCPRetryWait)
		}
		log.Printf("Claude host: gave up attaching the agenthail MCP server to %s: %v", id, err)
	}()
}

func (c *Claude) reattachMCP(id string) (stop bool, err error) {
	credentials, err := c.Opening()
	if err != nil || credentials == nil {
		return true, err
	}
	ctx, cancel := context.WithTimeout(context.Background(), surface.SessionStartTimeout)
	defer cancel()
	token, err := claudeHostToken(ctx, credentials, id, true)
	if err != nil {
		return false, err
	}
	_, err = c.host.client.ReplaceMCP(ctx, id, claudehost.MCPServer{URL: credentials.URL(), Token: token})
	switch {
	case err == nil:
		log.Printf("Claude host: attached the agenthail MCP server to %s after it failed to connect", id)
		return true, nil
	case claudehost.IsCode(err, "not_open"):
		return true, err
	}
	return false, err
}

func (c *Claude) startMCPRetry(id string) bool {
	c.mcpRetryMu.Lock()
	defer c.mcpRetryMu.Unlock()
	if c.mcpRetrying[id] {
		return false
	}
	if c.mcpRetrying == nil {
		c.mcpRetrying = map[string]bool{}
	}
	c.mcpRetrying[id] = true
	return true
}

func (c *Claude) endMCPRetry(id string) {
	c.mcpRetryMu.Lock()
	defer c.mcpRetryMu.Unlock()
	delete(c.mcpRetrying, id)
}
