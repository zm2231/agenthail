package codexsurface

import (
	"context"
	"fmt"
	"os"

	"github.com/zm2231/agenthail/internal/surface"
)

func (c *Codex) desktopAppServer(ctx context.Context) (*surface.AppServer, error) {
	desktop, err := c.openDesktop(ctx)
	if err != nil {
		return nil, err
	}
	defer desktop.Close()
	host, reported := desktopLocalHost(ctx, desktop)
	switch {
	case reported && host.Fatal != "":
		return nil, fmt.Errorf("Codex Desktop's app-server stopped: %s", host.Fatal)
	case reported && host.State != "" && host.State != "connected":
		return nil, fmt.Errorf("Codex Desktop's app-server is %s", host.State)
	}
	if _, err := c.loadedThreadIDs(ctx, desktop, 1); err != nil {
		return nil, err
	}
	server := &surface.AppServer{Mode: c.desktopAppServerMode(ctx, desktop)}
	if reported {
		server.HostID, server.Version, server.Transport = host.HostID, host.AppServerVersion, host.Transport
	}
	if *server == (surface.AppServer{}) {
		return nil, nil
	}
	return server, nil
}

func codexServerProcess(ctx context.Context, client codexClient) (int64, error) {
	response, err := client.Request(ctx, "server/diagnostics", map[string]any{}, codexAppServerWait)
	if err != nil {
		return 0, err
	}
	result, _ := response["result"].(map[string]any)
	process, _ := result["process"].(map[string]any)
	id, _ := process["id"].(float64)
	if id <= 0 {
		return 0, fmt.Errorf("server/diagnostics named no app-server process")
	}
	return int64(id), nil
}

// One process answering both the Desktop bridge and the daemon socket is a shared server.
func (c *Codex) desktopAppServerMode(ctx context.Context, desktop codexClient) surface.AppServerMode {
	if !c.managed {
		return ""
	}
	managed, err := c.dialManaged(ctx)
	if err != nil {
		if _, err := codexServerProcess(ctx, desktop); err != nil {
			return ""
		}
		return surface.AppServerPrivate
	}
	defer managed.Close()
	shared, known := c.sharedVerdictFor(ctx, desktop, managed)
	switch {
	case !known:
		return ""
	case shared:
		return surface.AppServerShared
	default:
		return surface.AppServerPrivate
	}
}

func (c *Codex) desktopShared(ctx context.Context, desktop, managed codexClient) bool {
	shared, _ := c.sharedVerdictFor(ctx, desktop, managed)
	return shared
}

// The verdict holds until Desktop's renderer target or the daemon's socket
// changes, since either means a relaunched process. An app-server that cannot
// name its process is remembered too, so it is not asked on every pass.
type codexSharedVerdict struct {
	target string
	socket os.FileInfo
	shared bool
	known  bool
}

func (c *Codex) sharedVerdictFor(ctx context.Context, desktop, managed codexClient) (bool, bool) {
	if connected, known := c.forwardVerdict(); known {
		return connected, true
	}
	target := ""
	if bridge, ok := desktop.(*desktopCodexClient); ok && bridge.conn != nil {
		target = bridge.conn.target
	}
	var socket os.FileInfo
	if client, ok := managed.(*managedCodexClient); ok && client.server != nil {
		socket = client.server.info
	}
	cacheable := target != "" && socket != nil
	if cacheable {
		c.sharedMu.Lock()
		verdict := c.sharedVerdict
		c.sharedMu.Unlock()
		if verdict != nil && verdict.target == target && os.SameFile(verdict.socket, socket) && verdict.socket.ModTime().Equal(socket.ModTime()) {
			return verdict.shared, verdict.known
		}
	}
	shared, known := false, false
	if desktopProcess, err := codexServerProcess(ctx, desktop); err == nil {
		if daemonProcess, err := codexServerProcess(ctx, managed); err == nil {
			shared, known = desktopProcess == daemonProcess, true
		}
	}
	if cacheable && ctx.Err() == nil {
		c.sharedMu.Lock()
		c.sharedVerdict = &codexSharedVerdict{target: target, socket: socket, shared: shared, known: known}
		c.sharedMu.Unlock()
	}
	return shared, known
}
