// Package mcpstdio serves a session the Agenthail tools over stdio, relaying
// every call to the daemon's MCP socket. The daemon names the caller from the
// socket's peer process, so nothing here carries a credential.
package mcpstdio

import (
	"context"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"net"
	"net/http"
	"os"
	"sync/atomic"
	"syscall"
	"time"

	"github.com/modelcontextprotocol/go-sdk/jsonrpc"
	"github.com/modelcontextprotocol/go-sdk/mcp"
	"github.com/zm2231/agenthail/internal/agenttools"
)

const (
	firstRetry = 250 * time.Millisecond
	lastRetry  = 5 * time.Second

	firstDialRetry = 25 * time.Millisecond
	lastDialRetry  = 500 * time.Millisecond
)

type waits struct {
	// start bounds how long the relay holds the session's handshake for the
	// daemon: past the daemon's own wait for a new session's registration, and
	// well inside the time Claude allows a server to start.
	start time.Duration
	// call bounds how long a tool call waits to reach a daemon that is away.
	call time.Duration
}

func Run(ctx context.Context, socket, version string, in io.ReadCloser, out io.WriteCloser) error {
	return run(ctx, socket, version, in, out, waits{start: 8 * time.Second, call: 30 * time.Second})
}

func run(ctx context.Context, socket, version string, in io.ReadCloser, out io.WriteCloser, wait waits) error {
	server := mcp.NewServer(&mcp.Implementation{Name: "agenthail", Version: version}, &mcp.ServerOptions{
		Capabilities: &mcp.ServerCapabilities{Tools: &mcp.ToolCapabilities{ListChanged: true}},
		Instructions: agenttools.ServerInstructions,
	})
	relay := &relay{server: server, client: mcp.NewClient(&mcp.Implementation{Name: "agenthail-stdio", Version: version}, nil), socket: socket, callWait: wait.call}
	server.AddReceivingMiddleware(relay.holdPartialTools)
	relayCtx, stop := context.WithCancel(ctx)
	defer stop()
	startCtx, started := context.WithTimeout(relayCtx, wait.start)
	registered := relay.register(startCtx)
	started()
	session, err := server.Connect(ctx, &mcp.IOTransport{Reader: in, Writer: out}, nil)
	if err != nil {
		return err
	}
	if !registered {
		go relay.register(relayCtx)
	}
	return session.Wait()
}

type relay struct {
	server   *mcp.Server
	client   *mcp.Client
	socket   string
	loaded   atomic.Bool
	callWait time.Duration
}

// Each AddTool can announce a change on its own, so a session that refetches mid-registration would see only some tools.
func (r *relay) holdPartialTools(next mcp.MethodHandler) mcp.MethodHandler {
	return func(ctx context.Context, method string, request mcp.Request) (mcp.Result, error) {
		switch {
		case r.loaded.Load():
		case method == "tools/list":
			return &mcp.ListToolsResult{Tools: []*mcp.Tool{}}, nil
		case method == "tools/call":
			return nil, &jsonrpc.Error{Code: jsonrpc.CodeInvalidRequest, Message: "Agenthail's tools are still loading"}
		}
		return next(ctx, method, request)
	}
}

// register adds the daemon's tools once it answers. Tools added after the
// session connected reach it through tools/list_changed.
func (r *relay) register(ctx context.Context) bool {
	transport := &mcp.StreamableClientTransport{Endpoint: "http://agenthail/mcp", HTTPClient: r.socketClient(), DisableStandaloneSSE: true}
	reported := ""
	for wait := firstRetry; ; wait = min(wait*2, lastRetry) {
		daemon, tools, err := r.list(ctx, transport)
		if err == nil {
			for _, tool := range tools {
				r.server.AddTool(tool, forward(daemon, tool.Name))
			}
			r.loaded.Store(true)
			if len(tools) > 0 {
				r.server.AddTool(tools[0], forward(daemon, tools[0].Name))
			}
			return true
		}
		if err.Error() != reported && ctx.Err() == nil {
			reported = err.Error()
			fmt.Fprintf(os.Stderr, "agenthail: no tools yet: %s\n", reported)
		}
		select {
		case <-ctx.Done():
			return false
		case <-time.After(wait):
		}
	}
}

func (r *relay) list(ctx context.Context, transport mcp.Transport) (*mcp.ClientSession, []*mcp.Tool, error) {
	daemon, err := r.client.Connect(ctx, transport, nil)
	if err != nil {
		return nil, nil, err
	}
	var tools []*mcp.Tool
	for tool, err := range daemon.Tools(ctx, nil) {
		if err != nil {
			_ = daemon.Close()
			return nil, nil, err
		}
		tools = append(tools, tool)
	}
	return daemon, tools, nil
}

func forward(daemon *mcp.ClientSession, name string) mcp.ToolHandler {
	return func(ctx context.Context, request *mcp.CallToolRequest) (*mcp.CallToolResult, error) {
		return daemon.CallTool(ctx, &mcp.CallToolParams{Meta: request.Params.Meta, Name: name, Arguments: request.Params.Arguments})
	}
}

// Only the dial is repeated: before a connection exists nothing was sent, so no call runs twice. Until the tools are loaded, register does its own waiting.
func (r *relay) socketClient() *http.Client {
	return &http.Client{Transport: &http.Transport{
		DialContext: func(ctx context.Context, _, _ string) (net.Conn, error) {
			deadline := time.Now().Add(r.callWait)
			for wait := firstDialRetry; ; wait = min(wait*2, lastDialRetry) {
				conn, err := (&net.Dialer{}).DialContext(ctx, "unix", r.socket)
				if err == nil || !r.loaded.Load() || !daemonAway(err) || time.Now().Add(wait).After(deadline) {
					return conn, err
				}
				select {
				case <-ctx.Done():
					return nil, ctx.Err()
				case <-time.After(wait):
				}
			}
		},
	}}
}

func daemonAway(err error) bool {
	return errors.Is(err, fs.ErrNotExist) || errors.Is(err, syscall.ECONNREFUSED)
}
