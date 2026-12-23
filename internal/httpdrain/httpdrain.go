package httpdrain

import (
	"context"
	"net"
	"net/http"
	"sync"
	"time"
)

const (
	ReadGrace   = time.Second
	unusedGrace = 100 * time.Millisecond
	answerGrace = 250 * time.Millisecond
	checkEvery  = 5 * time.Millisecond
)

type Server struct {
	http    *http.Server
	mu      sync.Mutex
	conns   map[net.Conn]connection
	calls   map[*call]struct{}
	closing chan struct{}
	cause   error
	grace   time.Duration
	quiet   time.Time
}

type connection struct {
	state http.ConnState
	since time.Time
}

type call struct {
	server  *Server
	cancel  context.CancelCauseFunc
	name    string
	changes bool
	stream  bool
}

type callKey struct{}

type Held struct {
	Name string
	Took time.Duration
	Cut  bool
}

func New(server *http.Server) *Server {
	s := &Server{http: server, conns: map[net.Conn]connection{}, calls: map[*call]struct{}{}, closing: make(chan struct{})}
	next := server.Handler
	server.Handler = http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { s.serve(w, r, next) })
	server.ConnState = s.track
	return s
}

func (s *Server) Serve(listener net.Listener) error { return s.http.Serve(listener) }

func (s *Server) track(conn net.Conn, state http.ConnState) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if state == http.StateClosed || state == http.StateHijacked {
		delete(s.conns, conn)
		return
	}
	s.conns[conn] = connection{state: state, since: time.Now()}
}

func (s *Server) serve(w http.ResponseWriter, r *http.Request, next http.Handler) {
	ctx, cancel := context.WithCancelCause(r.Context())
	defer cancel(nil)
	c := &call{server: s, cancel: cancel, name: r.Method + " " + r.URL.Path, changes: r.Method != http.MethodGet && r.Method != http.MethodHead}
	s.mu.Lock()
	s.calls[c] = struct{}{}
	s.mu.Unlock()
	defer func() {
		s.mu.Lock()
		delete(s.calls, c)
		s.mu.Unlock()
	}()
	next.ServeHTTP(w, r.WithContext(context.WithValue(ctx, callKey{}, c)))
}

func Describe(ctx context.Context, name string, changes bool) {
	if c, ok := ctx.Value(callKey{}).(*call); ok {
		c.server.mu.Lock()
		c.name, c.changes = name, changes
		c.server.mu.Unlock()
	}
}

func Stream(ctx context.Context) {
	c, ok := ctx.Value(callKey{}).(*call)
	if !ok {
		return
	}
	c.server.mu.Lock()
	defer c.server.mu.Unlock()
	c.stream, c.changes = true, false
	if c.server.cause != nil {
		c.cancel(c.server.cause)
	}
}

func Closing(ctx context.Context) <-chan struct{} {
	if c, ok := ctx.Value(callKey{}).(*call); ok {
		return c.server.closing
	}
	return nil
}

// Close gives reads at most ReadGrace and changes all of grace, since a caller
// that never hears back may repeat its change. It returns within a quarter of a
// second of grace.
func (s *Server) Close(cause error, grace time.Duration) []Held {
	began := time.Now()
	s.mu.Lock()
	if s.cause != nil {
		s.mu.Unlock()
		return nil
	}
	s.cause, s.grace = cause, grace
	close(s.closing)
	for c := range s.calls {
		if c.stream {
			c.cancel(cause)
		}
	}
	s.mu.Unlock()
	// Shutdown's own wait backs off to half a second, so the loop below does the waiting.
	shutdown, stop := context.WithCancel(context.Background())
	var stopped sync.WaitGroup
	stopped.Go(func() { _ = s.http.Shutdown(shutdown) })
	defer func() {
		stop()
		stopped.Wait()
		_ = s.http.Close()
	}()
	held := map[*call]*Held{}
	for {
		since := time.Since(began)
		if s.settled(cause, since, held) {
			return report(held, since)
		}
		time.Sleep(checkEvery)
	}
}

func (s *Server) settled(cause error, since time.Duration, held map[*call]*Held) bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	open := false
	for conn, c := range s.conns {
		switch {
		case c.state == http.StateNew && time.Since(c.since) >= unusedGrace:
			go conn.Close()
		case c.state == http.StateNew, c.state == http.StateActive:
			open = true
		}
	}
	for c, h := range held {
		if _, running := s.calls[c]; !running && h.Took == 0 {
			h.Took = since
		}
	}
	waiting := false
	for c := range s.calls {
		grace := s.grace
		if !c.changes {
			grace = min(grace, ReadGrace)
		}
		if since >= min(grace, ReadGrace) && !c.stream && held[c] == nil {
			held[c] = &Held{Name: c.name}
		}
		if h := held[c]; h != nil && since >= grace && !h.Cut {
			h.Cut = true
			c.cancel(cause)
		}
		if since < grace+answerGrace {
			waiting = true
		}
	}
	if len(s.calls) > 0 {
		s.quiet = time.Time{}
		return !waiting
	}
	if s.quiet.IsZero() {
		s.quiet = time.Now()
	}
	return !open || time.Since(s.quiet) >= answerGrace
}

func report(held map[*call]*Held, since time.Duration) []Held {
	var all []Held
	for _, h := range held {
		if h.Took == 0 {
			h.Took = since
		}
		all = append(all, *h)
	}
	return all
}
