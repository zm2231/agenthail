package mcpstdio

import (
	"context"
	"fmt"
	"io"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"sync/atomic"
	"testing"
	"time"

	"github.com/modelcontextprotocol/go-sdk/jsonrpc"
	"github.com/modelcontextprotocol/go-sdk/mcp"
)

const daemonTools = 200

func fakeDaemon(t *testing.T, ready *atomic.Bool) string {
	t.Helper()
	server := mcp.NewServer(&mcp.Implementation{Name: "daemon", Version: "test"}, &mcp.ServerOptions{SupportedProtocolVersions: []string{"2026-07-28", "2025-11-25", "2025-06-18"}})
	for i := range daemonTools {
		mcp.AddTool(server, &mcp.Tool{Name: fmt.Sprintf("tool_%03d", i)}, func(context.Context, *mcp.CallToolRequest, struct{}) (*mcp.CallToolResult, any, error) {
			return &mcp.CallToolResult{Content: []mcp.Content{&mcp.TextContent{Text: "ok"}}}, nil, nil
		})
	}
	server.AddReceivingMiddleware(func(next mcp.MethodHandler) mcp.MethodHandler {
		return func(ctx context.Context, method string, request mcp.Request) (mcp.Result, error) {
			if method == "tools/list" && !ready.Load() {
				return nil, &jsonrpc.Error{Code: jsonrpc.CodeInvalidRequest, Message: "not yet"}
			}
			return next(ctx, method, request)
		}
	})
	dir, err := os.MkdirTemp("/tmp", "ahr")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { os.RemoveAll(dir) })
	socket := filepath.Join(dir, "mcp.sock")
	listener, err := net.Listen("unix", socket)
	if err != nil {
		t.Fatal(err)
	}
	httpServer := &http.Server{Handler: mcp.NewStreamableHTTPHandler(func(*http.Request) *mcp.Server { return server }, &mcp.StreamableHTTPOptions{Stateless: true, JSONResponse: true})}
	go httpServer.Serve(listener)
	t.Cleanup(func() { httpServer.Close() })
	return socket
}

func TestASessionNeverSeesPartOfTheToolsTheRelayAddsLate(t *testing.T) {
	defer func(wait time.Duration) { startWait = wait }(startWait)
	startWait = 50 * time.Millisecond
	var ready atomic.Bool
	socket := fakeDaemon(t, &ready)
	clientIn, relayOut := io.Pipe()
	relayIn, clientOut := io.Pipe()
	ctx, cancel := context.WithCancel(context.Background())
	t.Cleanup(cancel)
	go Run(ctx, socket, "test", relayIn, relayOut)
	changed := make(chan struct{}, 1)
	client := mcp.NewClient(&mcp.Implementation{Name: "session", Version: "test"}, &mcp.ClientOptions{
		ToolListChangedHandler: func(context.Context, *mcp.ToolListChangedRequest) {
			select {
			case changed <- struct{}{}:
			default:
			}
		},
	})
	session, err := client.Connect(ctx, &mcp.IOTransport{Reader: clientIn, Writer: clientOut}, nil)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { session.Close() })
	ready.Store(true)
	deadline := time.Now().Add(15 * time.Second)
	for {
		listed, err := session.ListTools(ctx, nil)
		if err != nil {
			t.Fatal(err)
		}
		if n := len(listed.Tools); n != 0 && n != daemonTools {
			t.Fatalf("the session saw %d of the %d tools while the relay added them", n, daemonTools)
		}
		if len(listed.Tools) == daemonTools {
			break
		}
		if time.Now().After(deadline) {
			t.Fatal("the relay never listed the daemon's tools")
		}
	}
	select {
	case <-changed:
	case <-time.After(5 * time.Second):
		t.Fatal("the session was never told its tools changed")
	}
	result, err := session.CallTool(ctx, &mcp.CallToolParams{Name: fmt.Sprintf("tool_%03d", daemonTools-1)})
	if err != nil || result.IsError {
		t.Fatalf("calling the last tool after the change: %v %+v", err, result)
	}
}

type countedDaemon struct {
	socket string
	calls  atomic.Int32
	server atomic.Pointer[http.Server]
	serve  func()
}

func (d *countedDaemon) stop() { d.server.Load().Close() }

func countingDaemon(t *testing.T, drop *atomic.Bool) *countedDaemon {
	t.Helper()
	dir, err := os.MkdirTemp("/tmp", "ahr")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { os.RemoveAll(dir) })
	d := &countedDaemon{socket: filepath.Join(dir, "mcp.sock")}
	server := mcp.NewServer(&mcp.Implementation{Name: "daemon", Version: "test"}, nil)
	mcp.AddTool(server, &mcp.Tool{Name: "send"}, func(context.Context, *mcp.CallToolRequest, struct{}) (*mcp.CallToolResult, any, error) {
		d.calls.Add(1)
		if drop.Load() {
			d.stop()
		}
		return &mcp.CallToolResult{Content: []mcp.Content{&mcp.TextContent{Text: "ok"}}}, nil, nil
	})
	handler := mcp.NewStreamableHTTPHandler(func(*http.Request) *mcp.Server { return server }, &mcp.StreamableHTTPOptions{Stateless: true, JSONResponse: true})
	d.serve = func() {
		listener, err := net.Listen("unix", d.socket)
		if err != nil {
			t.Error(err)
			return
		}
		httpServer := &http.Server{Handler: handler}
		d.server.Store(httpServer)
		go httpServer.Serve(listener)
	}
	d.serve()
	t.Cleanup(d.stop)
	return d
}

func relayedSession(t *testing.T, socket string) *mcp.ClientSession {
	t.Helper()
	clientIn, relayOut := io.Pipe()
	relayIn, clientOut := io.Pipe()
	ctx, cancel := context.WithCancel(context.Background())
	t.Cleanup(cancel)
	go Run(ctx, socket, "test", relayIn, relayOut)
	session, err := mcp.NewClient(&mcp.Implementation{Name: "session", Version: "test"}, nil).Connect(ctx, &mcp.IOTransport{Reader: clientIn, Writer: clientOut}, nil)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { session.Close() })
	return session
}

func TestACallMadeWhileTheDaemonRestartsRunsOnceItIsBack(t *testing.T) {
	d := countingDaemon(t, new(atomic.Bool))
	session := relayedSession(t, d.socket)
	d.stop()
	time.AfterFunc(700*time.Millisecond, d.serve)
	result, err := session.CallTool(t.Context(), &mcp.CallToolParams{Name: "send"})
	if err != nil || result.IsError {
		t.Fatalf("a call made during a restart: %v %+v", err, result)
	}
	if n := d.calls.Load(); n != 1 {
		t.Fatalf("the call ran %d times", n)
	}
}

func TestACallTheDaemonMayHaveReadIsNotSentAgain(t *testing.T) {
	var drop atomic.Bool
	d := countingDaemon(t, &drop)
	session := relayedSession(t, d.socket)
	drop.Store(true)
	time.AfterFunc(300*time.Millisecond, func() {
		drop.Store(false)
		d.serve()
	})
	if result, err := session.CallTool(t.Context(), &mcp.CallToolParams{Name: "send"}); err == nil && !result.IsError {
		t.Fatalf("a call whose answer was lost succeeded: %+v", result)
	}
	time.Sleep(600 * time.Millisecond)
	if n := d.calls.Load(); n != 1 {
		t.Fatalf("a call whose answer was lost ran %d times", n)
	}
	if result, err := session.CallTool(t.Context(), &mcp.CallToolParams{Name: "send"}); err != nil || result.IsError {
		t.Fatalf("the next call: %v %+v", err, result)
	}
}

func TestACallCanceledDuringARestartIsNeverSent(t *testing.T) {
	d := countingDaemon(t, new(atomic.Bool))
	session := relayedSession(t, d.socket)
	d.stop()
	ctx, cancel := context.WithTimeout(t.Context(), 200*time.Millisecond)
	defer cancel()
	if _, err := session.CallTool(ctx, &mcp.CallToolParams{Name: "send"}); err == nil {
		t.Fatal("a call canceled with the daemon stopped succeeded")
	}
	d.serve()
	time.Sleep(700 * time.Millisecond)
	if n := d.calls.Load(); n != 0 {
		t.Fatalf("the canceled call ran %d times", n)
	}
}

func TestACallToADaemonThatStaysDownFailsOnceItsWaitEnds(t *testing.T) {
	defer func(wait time.Duration) { callDialWait = wait }(callDialWait)
	callDialWait = 300 * time.Millisecond
	d := countingDaemon(t, new(atomic.Bool))
	session := relayedSession(t, d.socket)
	d.stop()
	if result, err := session.CallTool(t.Context(), &mcp.CallToolParams{Name: "send"}); err == nil && !result.IsError {
		t.Fatalf("a call with no daemon succeeded: %+v", result)
	}
	d.serve()
	if result, err := session.CallTool(t.Context(), &mcp.CallToolParams{Name: "send"}); err != nil || result.IsError {
		t.Fatalf("the next call: %v %+v", err, result)
	}
}
