package codexforward

import (
	"bufio"
	"bytes"
	"context"
	"crypto/subtle"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"syscall"
	"time"

	"github.com/zm2231/agenthail/internal/portholder"
)

const (
	headLimit     = 8 << 10
	headTimeout   = 5 * time.Second
	dialTimeout   = 5 * time.Second
	ensureTimeout = 75 * time.Second
)

var retryInterval = 10 * time.Second

const RefusedSecret = "a request without the secret path"

type Forward struct {
	statePath string
	socket    string
	logf      func(string, ...any)

	ensure   func(context.Context) error
	ensureMu sync.Mutex
	ensuring *ensureCall
	changes  chan struct{}

	mu      sync.Mutex
	state   State
	serving bool
	problem string
	refused string
	logged  map[string]bool

	active atomic.Int64
}

// ensure starts Codex's daemon when a Desktop connection finds its socket
// down, so Desktop is never left retrying against a stopped daemon.
func New(statePath, socket string, ensure func(context.Context) error, logf func(string, ...any)) *Forward {
	return &Forward{statePath: statePath, socket: socket, ensure: ensure, logf: logf, logged: map[string]bool{}, changes: make(chan struct{}, 1)}
}

func (f *Forward) Changes() <-chan struct{} { return f.changes }

type Status struct {
	Serving            bool   `json:"serving"`
	Problem            string `json:"problem,omitempty"`
	URL                string `json:"-"`
	DesktopConnections int    `json:"desktopConnections"`
	LastRefusal        string `json:"lastRefusal,omitempty"`
}

func (f *Forward) Status() Status {
	f.mu.Lock()
	defer f.mu.Unlock()
	status := Status{Serving: f.serving, Problem: f.problem, DesktopConnections: f.Active(), LastRefusal: f.refused}
	if f.serving {
		status.URL = f.state.URL()
	}
	return status
}

// Active counts connections spliced onto the control socket now. Only Codex
// Desktop is given the secret URL, so a live connection is Desktop's.
func (f *Forward) Active() int { return int(f.active.Load()) }

// Serving reports whether the forward holds its port, and why not.
func (f *Forward) Serving() (bool, string) {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.serving, f.problem
}

// Run serves until ctx ends. A recorded port held by another process is
// retried rather than moved: a running Desktop only knows the recorded one.
func (f *Forward) Run(ctx context.Context) {
	for {
		listener, err := f.listen()
		if err == nil {
			f.setServing(true, "")
			f.serve(ctx, listener)
			f.setServing(false, "")
			if ctx.Err() != nil {
				return
			}
		} else {
			f.setServing(false, err.Error())
			f.logOnce("listen:"+err.Error(), "codex desktop forward: %s; retrying every %s", err, retryInterval)
		}
		select {
		case <-ctx.Done():
			return
		case <-time.After(retryInterval):
		}
	}
}

func (f *Forward) setServing(serving bool, problem string) {
	f.mu.Lock()
	changed := f.serving != serving || f.problem != problem
	f.serving, f.problem = serving, problem
	f.mu.Unlock()
	if changed {
		select {
		case f.changes <- struct{}{}:
		default:
		}
	}
}

func (f *Forward) listen() (net.Listener, error) {
	state, err := Load(f.statePath)
	switch {
	case err == nil:
		listener, listenErr := net.Listen("tcp", net.JoinHostPort("127.0.0.1", strconv.Itoa(state.Port)))
		if listenErr == nil {
			f.mu.Lock()
			f.state = state
			f.mu.Unlock()
			return listener, nil
		}
		if errors.Is(listenErr, syscall.EADDRINUSE) {
			holder := portholder.Describe(state.Port)
			if holder == "" {
				holder = "a process that could not be named"
			}
			return nil, fmt.Errorf("port %d on 127.0.0.1 is in use by %s", state.Port, holder)
		}
		return nil, fmt.Errorf("listen on 127.0.0.1:%d: %w", state.Port, listenErr)
	case errors.Is(err, ErrNoState):
		return f.listenNew()
	default:
		return nil, err
	}
}

func (f *Forward) listenNew() (net.Listener, error) {
	secret, err := newSecret()
	if err != nil {
		return nil, err
	}
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		return nil, err
	}
	state := State{Port: listener.Addr().(*net.TCPAddr).Port, Secret: secret}
	if err := save(f.statePath, state); err != nil {
		_ = listener.Close()
		return nil, fmt.Errorf("record the forward's port: %w", err)
	}
	f.mu.Lock()
	f.state = state
	f.mu.Unlock()
	return listener, nil
}

func (f *Forward) serve(ctx context.Context, listener net.Listener) {
	stop := context.AfterFunc(ctx, func() { _ = listener.Close() })
	defer stop()
	defer listener.Close()
	f.mu.Lock()
	state := f.state
	f.mu.Unlock()
	f.logf("codex desktop forward: serving on 127.0.0.1:%d", state.Port)
	var conns sync.WaitGroup
	defer conns.Wait()
	for {
		conn, err := listener.Accept()
		if err != nil {
			if ctx.Err() == nil {
				f.logOnce("accept:"+err.Error(), "codex desktop forward: accept: %s", err)
			}
			return
		}
		conns.Go(func() { f.handle(ctx, conn, state) })
	}
}

func (f *Forward) handle(ctx context.Context, conn net.Conn, state State) {
	defer conn.Close()
	stopConn := context.AfterFunc(ctx, func() { _ = conn.Close() })
	defer stopConn()
	var head bytes.Buffer
	_ = conn.SetReadDeadline(time.Now().Add(headTimeout))
	request, err := http.ReadRequest(bufio.NewReader(io.TeeReader(io.LimitReader(conn, headLimit), &head)))
	if err != nil {
		f.refuse(conn, "an unreadable request")
		return
	}
	if reason := refusal(request, state); reason != "" {
		f.refuse(conn, reason)
		return
	}
	_ = conn.SetReadDeadline(time.Time{})
	upstream, err := f.dialDaemon(ctx)
	if err != nil {
		if ctx.Err() != nil {
			return
		}
		f.logOnce("dial", "codex desktop forward: Codex's app-server daemon is not reachable at %s: %s", f.socket, err)
		_, _ = io.WriteString(conn, "HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
		return
	}
	f.forget("dial")
	defer upstream.Close()
	if _, err := upstream.Write(head.Bytes()); err != nil {
		return
	}
	f.active.Add(1)
	defer f.active.Add(-1)
	stopUpstream := context.AfterFunc(ctx, func() { _ = upstream.Close() })
	defer stopUpstream()
	done := make(chan struct{}, 2)
	go func() {
		_, _ = io.Copy(upstream, conn)
		done <- struct{}{}
	}()
	go func() {
		_, _ = io.Copy(conn, upstream)
		done <- struct{}{}
	}()
	<-done
	_ = conn.Close()
	_ = upstream.Close()
	<-done
}

// ensureCall is one start of Codex's daemon that every connection finding
// the socket down waits on, each only until its own context ends.
type ensureCall struct {
	done chan struct{}
	err  error
}

func (f *Forward) dialDaemon(ctx context.Context) (net.Conn, error) {
	upstream, err := net.DialTimeout("unix", f.socket, dialTimeout)
	if err == nil || f.ensure == nil {
		return upstream, err
	}
	f.ensureMu.Lock()
	call := f.ensuring
	if call == nil {
		call = &ensureCall{done: make(chan struct{})}
		f.ensuring = call
		go func() {
			ensureCtx, cancel := context.WithTimeout(context.WithoutCancel(ctx), ensureTimeout)
			defer cancel()
			call.err = f.ensure(ensureCtx)
			f.ensureMu.Lock()
			f.ensuring = nil
			f.ensureMu.Unlock()
			close(call.done)
		}()
	}
	f.ensureMu.Unlock()
	select {
	case <-ctx.Done():
		return nil, ctx.Err()
	case <-call.done:
	}
	if call.err != nil {
		return nil, fmt.Errorf("%w; starting it failed: %v", err, call.err)
	}
	return net.DialTimeout("unix", f.socket, dialTimeout)
}

func refusal(request *http.Request, state State) string {
	port := strconv.Itoa(state.Port)
	switch {
	case request.Method != http.MethodGet:
		return "a request that is not GET"
	case !strings.EqualFold(request.Header.Get("Upgrade"), "websocket"):
		return "a request that is not a websocket upgrade"
	case request.Host != "127.0.0.1:"+port && request.Host != "localhost:"+port:
		return "a request for another host"
	case subtle.ConstantTimeCompare([]byte(request.RequestURI), []byte("/"+state.Secret)) != 1:
		return RefusedSecret
	}
	return ""
}

// refuse logs each kind of refusal once per daemon run, so a stray client
// cannot fill the log.
func (f *Forward) refuse(conn net.Conn, reason string) {
	f.mu.Lock()
	f.refused = reason
	f.mu.Unlock()
	f.logOnce("refuse:"+reason, "codex desktop forward: refused %s; later refusals of this kind are not logged", reason)
	_, _ = io.WriteString(conn, "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
}

func (f *Forward) logOnce(key, format string, args ...any) {
	f.mu.Lock()
	seen := f.logged[key]
	f.logged[key] = true
	f.mu.Unlock()
	if !seen {
		f.logf(format, args...)
	}
}

func (f *Forward) forget(key string) {
	f.mu.Lock()
	delete(f.logged, key)
	f.mu.Unlock()
}
