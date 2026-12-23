package daemon

import (
	"bufio"
	"bytes"
	"context"
	"crypto/x509"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"net/netip"
	"net/url"
	"reflect"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/buildinfo"
	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/registry/registrytest"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/codexsurface"
	"github.com/zm2231/agenthail/internal/testkit"
)

type federatedSurface struct {
	*daemonSurface
	mu        sync.Mutex
	messages  []string
	sources   []string
	persons   []string
	options   []surface.SendOptions
	usage     *surface.Usage
	subagents []surface.ClaudeSubagentLink
	open      map[string][]surface.Request
	answered  map[string]surface.Decision
	stopped   int
	stops     []string
	stopErr   error
	// kept names the transcripts of ended conversations the surface still
	// keeps, which stay in the catalog once it stops listing them.
	kept map[string]bool
}

func (f *federatedSurface) EndedConversation(transcript string) (bool, time.Time) {
	f.mu.Lock()
	defer f.mu.Unlock()
	return transcript != "" && f.kept[transcript], time.Time{}
}

func (f *federatedSurface) end(id string) {
	f.mu.Lock()
	defer f.mu.Unlock()
	if f.kept == nil {
		f.kept = map[string]bool{}
	}
	f.kept[f.sessions[id].Transcript] = true
	delete(f.sessions, id)
}

func (f *federatedSurface) Interrupt(context.Context, *surface.Session) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.stopped++
	return nil
}

func (f *federatedSurface) interrupts() int {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.stopped
}

func (s *federatedSurface) StopRun(_ context.Context, session *surface.Session) (surface.RunStop, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.stopErr != nil {
		return surface.RunStop{}, s.stopErr
	}
	s.stops = append(s.stops, session.ID)
	return surface.RunStop{Stopped: true}, nil
}

func (s *federatedSurface) stoppedRuns() []string {
	s.mu.Lock()
	defer s.mu.Unlock()
	return slices.Clone(s.stops)
}

func (s *federatedSurface) Requests(_ context.Context, session *surface.Session) (surface.RequestState, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	return surface.RequestState{PermissionMode: "default", Requests: s.open[session.ID]}, nil
}

func (s *federatedSurface) Respond(_ context.Context, session *surface.Session, requestID string, decision surface.Decision) (string, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.answered == nil {
		s.answered = map[string]surface.Decision{}
	}
	s.answered[session.ID+"/"+requestID] = decision
	return "allowed", nil
}

func (s *federatedSurface) Usage(context.Context) (*surface.Usage, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.usage == nil {
		return nil, codexsurface.ErrNoCodexUsage
	}
	return s.usage, nil
}

func (f *federatedSurface) ObserveClaudeRuns(context.Context) ([]surface.ClaudeRunObservation, error) {
	return nil, nil
}

func (f *federatedSurface) ObserveSessionClaudeRuns(context.Context, *surface.Session) ([]surface.ClaudeRunObservation, error) {
	return []surface.ClaudeRunObservation{}, nil
}

func (f *federatedSurface) ObserveClaudeSubagents(_ context.Context, session *surface.Session) ([]surface.ClaudeSubagentLink, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	var links []surface.ClaudeSubagentLink
	for _, link := range f.subagents {
		if link.ParentSessionID == session.ID {
			links = append(links, link)
		}
	}
	return links, nil
}

func (f *federatedSurface) ObserveAllClaudeSubagents(context.Context) ([]surface.ClaudeSubagentLink, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	return append([]surface.ClaudeSubagentLink(nil), f.subagents...), nil
}

func (f *federatedSurface) record(message string) {
	f.mu.Lock()
	f.messages = append(f.messages, message)
	f.mu.Unlock()
}

func (f *federatedSurface) senders() []string {
	f.mu.Lock()
	defer f.mu.Unlock()
	return append([]string(nil), f.sources...)
}

func (f *federatedSurface) delivered() []string {
	f.mu.Lock()
	defer f.mu.Unlock()
	return append([]string(nil), f.messages...)
}

func (f *federatedSurface) refusesBusy(session *surface.Session) bool {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.rejectBusy && f.sessions[session.ID].Status == surface.StatusBusy
}

func (f *federatedSurface) Send(ctx context.Context, session *surface.Session, message string) (*surface.SendResult, error) {
	if f.refusesBusy(session) {
		return &surface.SendResult{Accepted: false}, nil
	}
	f.mu.Lock()
	f.sources = append(f.sources, surface.SourceSessionID(ctx))
	f.persons = append(f.persons, surface.PersonName(ctx))
	f.mu.Unlock()
	f.record(message)
	if err := f.sendFailure(); err != nil {
		return nil, err
	}
	return &surface.SendResult{UUID: "remote-turn", Accepted: true}, nil
}

func (f *federatedSurface) SendWithOptions(ctx context.Context, session *surface.Session, message string, options surface.SendOptions) (*surface.SendResult, error) {
	if f.refusesBusy(session) {
		return &surface.SendResult{Accepted: false}, nil
	}
	f.mu.Lock()
	f.sources = append(f.sources, surface.SourceSessionID(ctx))
	f.persons = append(f.persons, surface.PersonName(ctx))
	f.options = append(f.options, options)
	f.mu.Unlock()
	f.record(message)
	if err := f.sendFailure(); err != nil {
		return nil, err
	}
	return &surface.SendResult{UUID: "remote-turn", Accepted: true}, nil
}

func (f *federatedSurface) failSends(err error) {
	f.daemonSurface.mu.Lock()
	defer f.daemonSurface.mu.Unlock()
	f.sendErr = err
}

func (f *federatedSurface) sendFailure() error {
	f.daemonSurface.mu.Lock()
	defer f.daemonSurface.mu.Unlock()
	return f.sendErr
}

func (f *federatedSurface) Steer(_ context.Context, _ *surface.Session, message string) error {
	f.record("steer:" + message)
	return nil
}

func (f *federatedSurface) List(context.Context) ([]surface.Session, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	result := make([]surface.Session, 0, len(f.sessions))
	for _, session := range f.sessions {
		result = append(result, session)
	}
	return result, nil
}

func (f *federatedSurface) Resolve(ctx context.Context, id string) (*surface.Session, error) {
	if f.resolveStalls {
		<-ctx.Done()
		return nil, ctx.Err()
	}
	f.mu.Lock()
	defer f.mu.Unlock()
	session, ok := f.sessions[id]
	if !ok {
		return nil, fmt.Errorf("not found")
	}
	return &session, nil
}

// Observe reports what the listing says, as a real surface reads the turn
// from the same thread status its listing does.
func (f *federatedSurface) Observe(_ context.Context, session *surface.Session) (*surface.TurnObservation, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	listed, ok := f.sessions[session.ID]
	if !ok {
		return &surface.TurnObservation{Status: surface.StatusIdle}, nil
	}
	return &surface.TurnObservation{Status: listed.Status, WaitingOn: listed.WaitingOn}, nil
}

type federationNode struct {
	daemon  *Daemon
	reg     *registry.Registry
	fake    *federatedSurface
	handler http.Handler
	server  *httptest.Server
	// listener is the server's listener under its TLS, so a restart can keep
	// its port.
	listener net.Listener
	address  string
	cancel   context.CancelFunc
	serving  context.CancelCauseFunc
	gate     *actionGate
}

const everyAnswer = 50

// actionGate drops the answers to the next N actions after applying them, or
// truncates their bodies after the headers went out.
// net/http replays a request carrying an Idempotency-Key for each idle
// connection it finds closed, so losing an answer for certain takes
// everyAnswer until drops is set back to 0.
type actionGate struct {
	// oldResolve answers a resolve as a host from before ambiguity carried
	// candidates: 409 ambiguous_target with no candidates.
	oldResolve atomic.Bool
	// noGitHubReads answers a GitHub read as a host from before the endpoint.
	noGitHubReads     atomic.Bool
	drops             atomic.Int32
	simulatorInstalls atomic.Int32
	truncate          atomic.Int32
	proxyDown         atomic.Bool
	// proxyRefusals counts the requests refused while proxyDown is set.
	proxyRefusals atomic.Int32
	// snapshotsDown refuses snapshots and catalog streams while the version
	// probe still answers. Set it with failSnapshots, which also ends the
	// streams already open.
	snapshotsDown atomic.Bool
	cutMu         sync.Mutex
	cut           chan struct{}
	older         atomic.Bool
	// uncompressed answers as a host that never compresses.
	uncompressed atomic.Bool
	streams      atomic.Int64
	// rootlessPrepare answers a move's prepare as a host that ignores its root.
	rootlessPrepare atomic.Bool
	// legacyMetadata, when set, is the session metadata body a host from
	// before subagent paging returns.
	legacyMetadata atomic.Pointer[string]
	// unversionedBodies answers body reads as a host from before body
	// versions: it ignores an expected version and returns none.
	unversionedBodies atomic.Bool
	// unlimitedResults answers as a host from before result limits and their larger body ranges.
	unlimitedResults atomic.Bool
	snapshots        atomic.Pointer[snapshotHold]
	versions         atomic.Pointer[snapshotHold]
	actions          atomic.Pointer[snapshotHold]
	transfers        atomic.Pointer[snapshotHold]
	// beyondVersion counts requests for anything other than /api/v1/version.
	beyondVersion atomic.Int32
	// ledgerDrops extends drops and truncate to ledger writes.
	ledgerDrops atomic.Bool
	// confirmLoss loses the next ledger confirm: confirmApplied answers
	// nothing after applying it, confirmUnsent drops it unapplied.
	confirmLoss atomic.Int32
	// confirmBlocked drops every ledger confirm unapplied while set.
	confirmBlocked atomic.Bool
	// newerSender, while it names a path, adds a key this host does not
	// define to every request for that path, as a newer host would send.
	newerSender atomic.Pointer[string]
	// digestRequests counts the ledger digest lookups this host answers.
	digestRequests atomic.Int32
	// refusePullsAfterWrite refuses every ledger pull once this host is sent a ledger write.
	refusePullsAfterWrite atomic.Bool
	// ledgerPulls counts the ledger pulls this host is sent; every ledger
	// sync round ends in one.
	ledgerPulls    atomic.Int32
	ledgerPullHold atomic.Pointer[snapshotHold]
	replayHold     atomic.Pointer[snapshotHold]
	pullsRefused   atomic.Bool
	digestsRefused atomic.Bool
	// beforeLedgerRead, when set, runs before this host answers a ledger pull.
	beforeLedgerRead atomic.Pointer[func(*http.Request)]
	// snapshotsServed counts the snapshots this host is asked for.
	snapshotsServed atomic.Int32
	// streamsEnded counts the catalog streams that have ended, as when the
	// follower drops one after an event it could not apply.
	streamsEnded atomic.Int32
	// beforeGap, when set, runs once before the next catalog stream request,
	// which is then answered as a cursor the host no longer retains.
	beforeGap atomic.Pointer[func()]
	gaps      atomic.Int32
	// movedTo, when set, answers every action as moved to that host.
	movedTo atomic.Pointer[string]
	// handovers holds every signed-handover request until released.
	handovers atomic.Pointer[snapshotHold]
	// streamHold parks every new catalog stream until released.
	streamHold atomic.Pointer[snapshotHold]
}

// failSnapshots ends every catalog stream, including one that has not
// answered yet, and refuses snapshots and new streams until snapshotsDown is
// cleared.
func (g *actionGate) failSnapshots() {
	g.snapshotsDown.Store(true)
	g.endStreams()
}

// endStreams ends every catalog stream open now; followers open new ones.
func (g *actionGate) endStreams() {
	g.cutMu.Lock()
	defer g.cutMu.Unlock()
	if g.cut != nil {
		close(g.cut)
	}
	g.cut = make(chan struct{})
}

func (g *actionGate) catalogStream() (<-chan struct{}, bool) {
	g.cutMu.Lock()
	defer g.cutMu.Unlock()
	if g.cut == nil {
		g.cut = make(chan struct{})
	}
	return g.cut, g.snapshotsDown.Load()
}

// unreadableUpserts rewrites the catalog stream's upsert of a session named
// "unreadable ..." into one whose session is a number, as a host with another
// payload shape might send. Its snapshot still carries the row.
type unreadableUpserts struct{ http.ResponseWriter }

func (w unreadableUpserts) Write(p []byte) (int, error) {
	if bytes.Contains(p, []byte("event: session.upserted\n")) && bytes.Contains(p, []byte(`"name":"unreadable `)) {
		if _, err := w.ResponseWriter.Write(bytes.Replace(p, []byte(`"session":{`), []byte(`"session":7,"was":{`), 1)); err != nil {
			return 0, err
		}
		return len(p), nil
	}
	return w.ResponseWriter.Write(p)
}

func (w unreadableUpserts) Flush() { http.NewResponseController(w.ResponseWriter).Flush() }

func (w unreadableUpserts) Unwrap() http.ResponseWriter { return w.ResponseWriter }

const (
	confirmApplied = 1
	confirmUnsent  = 2
)

func (g *actionGate) gated(path string) bool {
	return path == "/api/v1/actions" || (g.ledgerDrops.Load() && strings.HasPrefix(path, "/api/v1/ledger/") && !strings.HasPrefix(path, "/api/v1/ledger/sync/"))
}

// snapshotHold parks the requests it is installed for until release is closed.
type snapshotHold struct {
	waiting atomic.Int32
	release chan struct{}
}

func (g *actionGate) take() bool {
	for {
		left := g.drops.Load()
		if left <= 0 {
			return false
		}
		if g.drops.CompareAndSwap(left, left-1) {
			return true
		}
	}
}

func allowLoopbackHosts(t *testing.T) {
	t.Helper()
	original := hosts.TailnetPrefixes
	hosts.TailnetPrefixes = append(append([]netip.Prefix(nil), original...), netip.MustParsePrefix("127.0.0.0/8"))
	t.Cleanup(func() { hosts.TailnetPrefixes = original })
}

func newFederationNode(t *testing.T, sessionIDs ...string) *federationNode {
	t.Helper()
	allowLoopbackHosts(t)
	reg, err := registry.Open(registrytest.Path(t))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = reg.Close() })
	sessions := map[string]surface.Session{}
	cwd := t.TempDir()
	for _, id := range sessionIDs {
		session := surface.Session{ID: id, Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Name: "work " + id, Cwd: cwd, Status: surface.StatusIdle, Source: "vscode", Transport: "desktop", LastActive: time.Now()}
		sessions[id] = session
		if err := reg.RecordObservedSession(session); err != nil {
			t.Fatal(err)
		}
	}
	fake := &federatedSurface{daemonSurface: &daemonSurface{sessions: sessions, observations: map[string]*surface.TurnObservation{}, accepted: true, caps: surface.Capabilities{Send: true, Steer: true, Interrupt: true, Stream: true, Compact: true, Model: true, Goal: true, GoalSet: true}}}
	d := newTestDaemon(t, reg, []surface.Surface{fake})
	d.federation.downGrace = 200 * time.Millisecond
	node := &federationNode{daemon: d, reg: reg, fake: fake, gate: &actionGate{}}
	node.handler = d.dashboardHandler(&dashboardServer{token: dashboardTestToken})
	d.discoverCatalog(context.Background())
	return node
}

func (n *federationNode) serve(t *testing.T, listener net.Listener) {
	t.Helper()
	gated := http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		r.Header.Set("X-Forwarded-For", "100.64.0.9")
		if n.gate.uncompressed.Load() || n.gate.unversionedBodies.Load() || n.gate.rootlessPrepare.Load() {
			r.Header.Del("Accept-Encoding")
		}
		if n.gate.proxyDown.Load() {
			n.gate.proxyRefusals.Add(1)
			http.Error(w, "bad gateway", http.StatusBadGateway)
			return
		}
		if r.URL.Path != "/api/v1/version" {
			n.gate.beyondVersion.Add(1)
		}
		if r.URL.Path == "/api/v1/simulator/install" {
			n.gate.simulatorInstalls.Add(1)
		}
		if r.URL.Path == githubReadPath && n.gate.noGitHubReads.Load() {
			identity, _ := n.reg.HostIdentity()
			w.Header().Set(hosts.ResponseHeader, identity.ID)
			writeAPIError(w, http.StatusNotFound, "unknown_route", "This Agenthail has no "+r.URL.Path+"; it runs an older version.")
			return
		}
		if r.URL.Path == "/api/v1/resolve" && n.gate.oldResolve.Load() {
			identity, _ := n.reg.HostIdentity()
			w.Header().Set(hosts.ResponseHeader, identity.ID)
			writeAPIError(w, http.StatusConflict, "ambiguous_target", "ambiguous session target \"laptop\" matches laptop-a, laptop-gadget")
			return
		}
		if r.URL.Path == "/api/v1/catalog-events" {
			if hold := n.gate.streamHold.Load(); hold != nil {
				hold.waiting.Add(1)
				<-hold.release
				return
			}
			if before := n.gate.beforeGap.Swap(nil); before != nil {
				(*before)()
				n.gate.gaps.Add(1)
				writeDashboardJSON(w, http.StatusConflict, map[string]any{"error": map[string]any{"code": "stream_gap"}})
				return
			}
			cut, down := n.gate.catalogStream()
			if down {
				http.Error(w, "bad gateway", http.StatusBadGateway)
				return
			}
			n.gate.streams.Add(1)
			w = unreadableUpserts{ResponseWriter: w}
			defer n.gate.streamsEnded.Add(1)
			ctx, cancel := context.WithCancel(r.Context())
			defer cancel()
			go func() {
				select {
				case <-cut:
					cancel()
				case <-ctx.Done():
				}
			}()
			r = r.WithContext(ctx)
		}
		if hold := n.gate.handovers.Load(); hold != nil && r.URL.Path == "/api/v1/session-handover" {
			hold.waiting.Add(1)
			<-hold.release
		}
		if r.URL.Path == "/api/v1/snapshot" {
			if n.gate.snapshotsDown.Load() {
				http.Error(w, "bad gateway", http.StatusBadGateway)
				return
			}
			n.gate.snapshotsServed.Add(1)
		}
		if hold := n.gate.versions.Load(); hold != nil && r.URL.Path == "/api/v1/version" {
			hold.waiting.Add(1)
			<-hold.release
		}
		if to := n.gate.movedTo.Load(); to != nil && r.URL.Path == "/api/v1/actions" {
			identity, _ := n.reg.HostIdentity()
			w.Header().Set(hosts.ResponseHeader, identity.ID)
			writeActionResult(w, actionResult{}, n.daemon.movedRefusal("moved-away", *to, *to))
			return
		}
		if hold := n.gate.actions.Load(); hold != nil && r.URL.Path == "/api/v1/actions" {
			hold.waiting.Add(1)
			<-hold.release
		}
		if r.URL.Path == "/api/v1/ledger/sync/events" {
			n.gate.ledgerPulls.Add(1)
			if hold := n.gate.ledgerPullHold.Load(); hold != nil {
				hold.waiting.Add(1)
				<-hold.release
			}
		}
		if hold := n.gate.replayHold.Load(); hold != nil && r.URL.Path == "/api/v1/ledger/sync/replay" {
			hold.waiting.Add(1)
			<-hold.release
		}
		if hold := n.gate.transfers.Load(); hold != nil && r.URL.Path == "/api/v1/session-move/transfer" {
			hold.waiting.Add(1)
			<-hold.release
		}
		if n.gate.older.Load() && r.URL.Path == "/api/v1/version" {
			identity, _ := n.reg.HostIdentity()
			w.Header().Set(hosts.ResponseHeader, identity.ID)
			w.Header().Set("Content-Type", "application/json")
			_ = json.NewEncoder(w).Encode(map[string]any{"protocol": 1, "minimumProtocol": 1, "maximumProtocol": 1, "hostId": identity.ID, "hostName": identity.Name})
			return
		}
		if body := n.gate.legacyMetadata.Load(); body != nil && r.URL.Path == "/api/v1/session-metadata" {
			identity, _ := n.reg.HostIdentity()
			w.Header().Set(hosts.ResponseHeader, identity.ID)
			w.Header().Set("Content-Type", "application/json")
			_, _ = io.WriteString(w, *body)
			return
		}
		if n.gate.unlimitedResults.Load() {
			query := r.URL.Query()
			query.Del("resultLimit")
			if r.URL.Path == "/api/v1/session-stream-body" {
				start, _ := strconv.Atoi(query.Get("start"))
				if end, err := strconv.Atoi(query.Get("end")); err == nil && end-start > 16<<10 {
					identity, _ := n.reg.HostIdentity()
					w.Header().Set(hosts.ResponseHeader, identity.ID)
					writeAPIError(w, http.StatusBadRequest, "invalid_range", "The body range is invalid.")
					return
				}
				if query.Get("end") == "" {
					query.Set("end", strconv.Itoa(start+(16<<10)))
				}
			}
			r.URL.RawQuery = query.Encode()
		}
		if n.gate.unversionedBodies.Load() && r.URL.Path == "/api/v1/session-stream-body" {
			query := r.URL.Query()
			query.Del("version")
			r.URL.RawQuery = query.Encode()
			recorder := httptest.NewRecorder()
			n.handler.ServeHTTP(recorder, r)
			var answer map[string]any
			if json.Unmarshal(recorder.Body.Bytes(), &answer) == nil {
				delete(answer, "version")
			}
			for key, values := range recorder.Header() {
				w.Header()[key] = values
			}
			w.Header().Del("Content-Length")
			w.WriteHeader(recorder.Code)
			_ = json.NewEncoder(w).Encode(answer)
			return
		}
		if n.gate.rootlessPrepare.Load() && r.URL.Path == "/api/v1/session-move/prepare" {
			recorder := httptest.NewRecorder()
			n.handler.ServeHTTP(recorder, r)
			var answer map[string]any
			_ = json.Unmarshal(recorder.Body.Bytes(), &answer)
			delete(answer, "root")
			for key, values := range recorder.Header() {
				w.Header()[key] = values
			}
			w.Header().Del("Content-Length")
			w.WriteHeader(recorder.Code)
			_ = json.NewEncoder(w).Encode(answer)
			return
		}
		if hold := n.gate.snapshots.Load(); hold != nil && r.URL.Path == "/api/v1/snapshot" {
			hold.waiting.Add(1)
			<-hold.release
		}
		if n.gate.gated(r.URL.Path) && n.gate.truncate.Add(-1) >= 0 {
			recorder := httptest.NewRecorder()
			n.handler.ServeHTTP(recorder, r)
			hijacker, ok := w.(http.Hijacker)
			if !ok {
				t.Error("response writer cannot hijack")
				return
			}
			conn, buffered, err := hijacker.Hijack()
			if err != nil {
				return
			}
			fmt.Fprintf(buffered, "HTTP/1.1 %d OK\r\n", recorder.Code)
			_ = recorder.Header().Write(buffered)
			fmt.Fprintf(buffered, "Content-Length: %d\r\n\r\n", recorder.Body.Len()+64)
			_, _ = buffered.Write(recorder.Body.Bytes()[:recorder.Body.Len()/2])
			_ = buffered.Flush()
			conn.Close()
			return
		}
		if r.URL.Path == "/api/v1/ledger/sync/digest" {
			n.gate.digestRequests.Add(1)
			if n.gate.digestsRefused.Load() {
				http.Error(w, "digests refused", http.StatusServiceUnavailable)
				return
			}
		}
		if n.gate.refusePullsAfterWrite.Load() && r.Method == http.MethodPost && strings.HasPrefix(r.URL.Path, "/api/v1/ledger/") && !strings.HasPrefix(r.URL.Path, "/api/v1/ledger/sync/") {
			n.gate.pullsRefused.Store(true)
		}
		if read := n.gate.beforeLedgerRead.Load(); read != nil && r.URL.Path == "/api/v1/ledger/sync/events" {
			(*read)(r)
		}
		if n.gate.pullsRefused.Load() && r.URL.Path == "/api/v1/ledger/sync/events" {
			http.Error(w, "pulls refused", http.StatusServiceUnavailable)
			return
		}
		if path := n.gate.newerSender.Load(); path != nil && *path == r.URL.Path {
			body, err := io.ReadAll(r.Body)
			if err != nil {
				t.Error(err)
				return
			}
			body = append([]byte(`{"addedByANewerHost":true,`), bytes.TrimPrefix(bytes.TrimSpace(body), []byte("{"))...)
			r.Body, r.ContentLength = io.NopCloser(bytes.NewReader(body)), int64(len(body))
		}
		if r.URL.Path == "/api/v1/ledger/sync/confirm" {
			if loss := n.gate.confirmLoss.Swap(0); loss != 0 || n.gate.confirmBlocked.Load() {
				if loss == confirmApplied {
					n.handler.ServeHTTP(httptest.NewRecorder(), r)
				}
				if conn, _, err := w.(http.Hijacker).Hijack(); err == nil {
					conn.Close()
				}
				return
			}
		}
		if n.gate.gated(r.URL.Path) && n.gate.take() {
			n.handler.ServeHTTP(httptest.NewRecorder(), r)
			hijacker, ok := w.(http.Hijacker)
			if !ok {
				t.Error("response writer cannot hijack")
				return
			}
			conn, _, err := hijacker.Hijack()
			if err == nil {
				conn.Close()
			}
			return
		}
		n.handler.ServeHTTP(w, r)
	})
	server := httptest.NewUnstartedServer(gated)
	serving, stopServing := context.WithCancelCause(context.Background())
	server.Config.BaseContext = func(net.Listener) context.Context { return serving }
	n.serving = stopServing
	if listener != nil {
		server.Listener.Close()
		server.Listener = listener
	}
	n.listener = server.Listener
	server.StartTLS()
	n.server = server
	n.address = server.Listener.Addr().(*net.TCPAddr).IP.String()
	t.Cleanup(n.stop)
}

// Close waits for active requests, so a stream a mirror reopens mid-stop must end with its context.
func (n *federationNode) stop() {
	n.serving(errDaemonStopping)
	n.server.CloseClientConnections()
	n.server.Close()
}

func (n *federationNode) endpoint() string {
	return "https://example.com:" + fmt.Sprint(n.server.Listener.Addr().(*net.TCPAddr).Port)
}

func (n *federationNode) start(t *testing.T, roots *x509.CertPool) {
	t.Helper()
	n.daemon.federation.rootCAs = roots
	ctx, cancel := context.WithCancel(context.Background())
	n.cancel = cancel
	n.daemon.startFederation(ctx)
	t.Cleanup(func() {
		cancel()
		n.daemon.stopFederation()
	})
}

func testRoots(server *httptest.Server) *x509.CertPool {
	roots := x509.NewCertPool()
	roots.AddCert(server.Certificate())
	return roots
}

func (n *federationNode) invite(t *testing.T) string {
	t.Helper()
	pairing, err := n.reg.CreateDevicePairing("peer", []string{"read", "control", registry.HostScope}, time.Minute)
	if err != nil {
		t.Fatal(err)
	}
	return "agenthail://pair?" + url.Values{"endpoint": []string{n.endpoint()}, "secret": []string{pairing.Secret}}.Encode()
}

func (n *federationNode) request(t *testing.T, method, target string, body any) *httptest.ResponseRecorder {
	t.Helper()
	var reader *bytes.Reader
	if body != nil {
		encoded, _ := json.Marshal(body)
		reader = bytes.NewReader(encoded)
	} else {
		reader = bytes.NewReader(nil)
	}
	request := httptest.NewRequest(method, target, reader)
	request.Header.Set("Authorization", "Bearer "+dashboardTestToken)
	request.AddCookie(browserCookie(t, n.reg))
	response := httptest.NewRecorder()
	n.handler.ServeHTTP(response, request)
	return response
}

func (n *federationNode) pair(t *testing.T, remote *federationNode, name string) registry.PairedHost {
	t.Helper()
	response := n.request(t, http.MethodPost, "/api/v1/hosts", map[string]string{"pairingUrl": remote.invite(t), "address": remote.address, "name": name})
	if response.Code != http.StatusCreated {
		t.Fatalf("pair status=%d body=%s", response.Code, response.Body.String())
	}
	if strings.Contains(response.Body.String(), "ahd_") {
		t.Fatalf("pairing response leaked a token: %s", response.Body.String())
	}
	record, err := n.reg.Host(name)
	if err != nil {
		t.Fatal(err)
	}
	return record
}

func (n *federationNode) snapshot(t *testing.T) dashboardState {
	t.Helper()
	response := n.request(t, http.MethodGet, "/api/v1/snapshot?fresh=1", nil)
	if response.Code != http.StatusOK {
		t.Fatalf("snapshot status=%d body=%s", response.Code, response.Body.String())
	}
	var state dashboardState
	if err := json.Unmarshal(response.Body.Bytes(), &state); err != nil {
		t.Fatal(err)
	}
	return state
}

// awaitReplayed drains held sends until the remote applies one. A catalog
// stream that opened while the proxy was down leaves the host unreachable
// until the mirror loop reconnects, and a drain skips a host that is not
// connected.
func awaitReplayed(t *testing.T, local, remote *federationNode, host *pairedHost, message string) {
	t.Helper()
	testkit.Eventually(t, "held send replayed", 10*time.Second, func() bool {
		local.daemon.drainHostDeliveries(context.Background(), host)
		return len(remote.fake.delivered()) > 0
	})
	local.daemon.drainHostDeliveries(context.Background(), host)
	if got := remote.fake.delivered(); len(got) != 1 || got[0] != surface.CLILabel+message {
		t.Fatalf("remote delivered=%v", got)
	}
}

func sessionsOf(state dashboardState, hostID string) []dashboardSession {
	result := []dashboardSession{}
	for _, session := range state.Sessions {
		if session.Host != nil && session.Host.ID == hostID {
			result = append(result, session)
		}
	}
	return result
}

func pairedFederation(t *testing.T) (*federationNode, *federationNode, registry.PairedHost) {
	t.Helper()
	return pairedFederationWith(t, func(*federation) {})
}

// pairedFederationWith lets configure set the local host's federation before
// it pairs, and so before its per-host loops start.
func pairedFederationWith(t *testing.T, configure func(*federation)) (*federationNode, *federationNode, registry.PairedHost) {
	t.Helper()
	return pairedFederationBuilt(t, configure, buildinfo.Identity{}, buildinfo.Identity{})
}

func pairedFederationBuilt(t *testing.T, configure func(*federation), localBuild, remoteBuild buildinfo.Identity) (*federationNode, *federationNode, registry.PairedHost) {
	t.Helper()
	t.Setenv("HOME", t.TempDir())
	remote := newFederationNode(t, "remote-a", "remote-b")
	remote.daemon.SetBuild(remoteBuild)
	local, record := pairWithRemote(t, remote, configure, localBuild)
	return local, remote, record
}

func pairWithRemote(t *testing.T, remote *federationNode, configure func(*federation), localBuild buildinfo.Identity) (*federationNode, registry.PairedHost) {
	t.Helper()
	remote.serve(t, nil)
	local := newFederationNode(t, "local-a")
	local.daemon.SetBuild(localBuild)
	local.daemon.federation.downGrace = 200 * time.Millisecond
	configure(local.daemon.federation)
	local.start(t, testRoots(remote.server))
	record := local.pair(t, remote, "vps")
	testkit.Eventually(t, "remote sessions mirrored", 10*time.Second, func() bool {
		return len(sessionsOf(local.snapshot(t), record.ID)) == 2
	})
	return local, record
}

func pairedWithUncompressedHost(t *testing.T, configure func(*federation)) (*federationNode, *federationNode, registry.PairedHost) {
	t.Helper()
	t.Setenv("HOME", t.TempDir())
	remote := newFederationNode(t, "remote-a", "remote-b")
	remote.gate.uncompressed.Store(true)
	local, record := pairWithRemote(t, remote, configure, buildinfo.Identity{})
	return local, remote, record
}

func TestAPersonsMessageToAnotherHostKeepsTheNameTheirOwnHostHasForThem(t *testing.T) {
	local, remote, record := pairedFederation(t)
	for node, name := range map[*federationNode]string{local: "Ada at her Mac", remote: "root"} {
		if err := node.reg.SetPersonName(name); err != nil {
			t.Fatal(err)
		}
	}
	qualified := hosts.Qualify(record.ID, "remote-a")
	for _, request := range []map[string]string{
		{"action": "send", "sessionId": qualified, "message": "from the app", "author": "person"},
		{"action": "send", "sessionId": "remote-a", "message": "typed on the server", "author": "person", "personName": "Someone Else"},
	} {
		node := local
		if request["sessionId"] == "remote-a" {
			node = remote
		}
		if response := node.request(t, http.MethodPost, "/api/v1/actions", request); response.Code != http.StatusOK {
			t.Fatalf("send status=%d body=%s", response.Code, response.Body.String())
		}
	}
	for _, invalid := range []map[string]string{
		{"author": "person", "sourceSessionId": surface.CLISessionID},
		{"author": "invalid", "sourceSessionId": surface.PersonSessionID},
	} {
		request := map[string]string{"action": "send", "sessionId": qualified, "message": "not the person"}
		for key, value := range invalid {
			request[key] = value
		}
		if response := local.request(t, http.MethodPost, "/api/v1/actions", request); response.Code != http.StatusBadRequest {
			t.Fatalf("%v: status=%d body=%s", invalid, response.Code, response.Body.String())
		}
	}
	remote.fake.mu.Lock()
	sources, persons := append([]string(nil), remote.fake.sources...), append([]string(nil), remote.fake.persons...)
	remote.fake.mu.Unlock()
	if len(sources) != 2 || sources[0] != surface.PersonSessionID || sources[1] != surface.PersonSessionID || persons[0] != "Ada at her Mac" || persons[1] != "root" {
		t.Fatalf("sources=%v persons=%v", sources, persons)
	}
}

func TestFederationMirrorsReadsAndDrivesRemoteSessions(t *testing.T) {
	local, remote, record := pairedFederation(t)
	remoteIdentity, _ := remote.reg.HostIdentity()
	if record.ID != remoteIdentity.ID || record.Address != remote.address {
		t.Fatalf("record=%+v remote=%+v", record, remoteIdentity)
	}
	state := local.snapshot(t)
	qualified := hosts.Qualify(record.ID, "remote-a")
	var mirrored *dashboardSession
	for index := range state.Sessions {
		session := state.Sessions[index]
		if session.ID == qualified {
			mirrored = &session
		}
		if session.ID == "local-a" && (session.Host == nil || session.Host.State != hostStateLocal) {
			t.Fatalf("local row host=%+v", session.Host)
		}
	}
	if mirrored == nil || mirrored.Host.Name != "vps" || mirrored.Host.State != hostStateConnected || mirrored.UnavailableReason != "" {
		t.Fatalf("mirrored=%+v", mirrored)
	}
	if owner, err := local.reg.SessionHost("remote-a"); err != nil || owner != record.ID {
		t.Fatalf("owner=%q err=%v", owner, err)
	}

	metadata := local.request(t, http.MethodGet, "/api/v1/session-metadata?id="+url.QueryEscape(qualified), nil)
	if metadata.Code != http.StatusOK || !strings.Contains(metadata.Body.String(), qualified) {
		t.Fatalf("metadata status=%d body=%s", metadata.Code, metadata.Body.String())
	}

	send := local.request(t, http.MethodPost, "/api/v1/actions", map[string]string{"action": "send", "sessionId": qualified, "message": "hello remote"})
	if send.Code != http.StatusOK || !strings.Contains(send.Body.String(), `"sessionId":"`+qualified+`"`) {
		t.Fatalf("send status=%d body=%s", send.Code, send.Body.String())
	}
	steer := local.request(t, http.MethodPost, "/api/v1/actions", map[string]string{"action": "steer", "sessionId": "vps::remote-b", "message": "turn left"})
	if steer.Code != http.StatusOK {
		t.Fatalf("steer status=%d body=%s", steer.Code, steer.Body.String())
	}
	if got := remote.fake.delivered(); len(got) != 2 || got[0] != surface.CLILabel+"hello remote" || got[1] != "steer:"+surface.CLILabel+"turn left" {
		t.Fatalf("remote delivered=%v", got)
	}
	if got := local.fake.delivered(); len(got) != 0 {
		t.Fatalf("local surface received remote traffic: %v", got)
	}

	crossHost := local.request(t, http.MethodPost, "/api/v1/actions", map[string]string{"action": "send", "sessionId": qualified, "sourceSessionId": "local-a", "message": "relay"})
	if got := remote.fake.delivered(); crossHost.Code != http.StatusOK || got[len(got)-1] != "relay" || !strings.HasPrefix(lastSender(t, remote), "unrepliable:") {
		t.Fatalf("cross-host status=%d body=%s delivered=%v from=%v", crossHost.Code, crossHost.Body.String(), got, remote.fake.senders())
	}
	unknown := local.request(t, http.MethodPost, "/api/v1/actions", map[string]string{"action": "send", "sessionId": "nowhere::x", "message": "lost"})
	if unknown.Code != http.StatusBadRequest || !strings.Contains(unknown.Body.String(), "unknown host") {
		t.Fatalf("unknown host status=%d body=%s", unknown.Code, unknown.Body.String())
	}

	resolved := local.request(t, http.MethodGet, "/api/v1/resolve?scope=remote&target=remote-a", nil)
	var answer resolveResponse
	if err := json.Unmarshal(resolved.Body.Bytes(), &answer); err != nil || len(answer.Matches) != 1 || answer.Matches[0].ID != qualified || answer.Matches[0].Host.Name != "vps" {
		t.Fatalf("resolve status=%d body=%s", resolved.Code, resolved.Body.String())
	}
	onHost := local.request(t, http.MethodGet, "/api/v1/resolve?scope=remote&host=vps&target=remote-b", nil)
	if err := json.Unmarshal(onHost.Body.Bytes(), &answer); err != nil || len(answer.Matches) != 1 || answer.Matches[0].ID != hosts.Qualify(record.ID, "remote-b") {
		t.Fatalf("host-scoped resolve status=%d body=%s", onHost.Code, onHost.Body.String())
	}
	if missing := local.request(t, http.MethodGet, "/api/v1/resolve?scope=remote&host=nowhere&target=remote-b", nil); missing.Code != http.StatusNotFound {
		t.Fatalf("unknown host resolve status=%d body=%s", missing.Code, missing.Body.String())
	}

	listing := local.request(t, http.MethodGet, "/api/v1/hosts", nil)
	if listing.Code != http.StatusOK || strings.Contains(listing.Body.String(), "ahd_") || !strings.Contains(listing.Body.String(), `"sessionCount":2`) {
		t.Fatalf("hosts status=%d body=%s", listing.Code, listing.Body.String())
	}
}

func TestFederationHostRowCollidingWithLocalSessionLeavesTheLocalRow(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	remote := newFederationNode(t, "remote-a", "moved")
	remote.serve(t, nil)
	local := newFederationNode(t, "moved")
	local.start(t, testRoots(remote.server))
	record := local.pair(t, remote, "vps")
	testkit.Eventually(t, "remote sessions mirrored", 10*time.Second, func() bool {
		return len(sessionsOf(local.snapshot(t), record.ID)) == 1
	})
	if owner, err := local.reg.SessionHost("moved"); err != nil || owner != "" {
		t.Fatalf("owner=%q err=%v", owner, err)
	}
	rows, err := local.reg.HostCatalogRows(record.ID)
	if err != nil || len(rows) != 1 || rows[0].Session.ID != "remote-a" {
		t.Fatalf("mirrored rows=%+v err=%v", rows, err)
	}
	for _, session := range local.snapshot(t).Sessions {
		if session.ID == hosts.Qualify(record.ID, "moved") {
			t.Fatalf("colliding host row shown: %+v", session)
		}
		if session.ID == "moved" && (session.Host == nil || session.Host.State != hostStateLocal || session.Name != "work moved") {
			t.Fatalf("local row changed: %+v", session)
		}
	}
	for _, id := range []string{"moved", "remote-a"} {
		session := remote.fake.sessions[id]
		session.Name = "renamed " + id
		session.LastActive = time.Now()
		remote.fake.sessions[id] = session
	}
	remote.daemon.discoverCatalog(context.Background())
	testkit.Eventually(t, "later upserts still mirrored", 10*time.Second, func() bool {
		rows := sessionsOf(local.snapshot(t), record.ID)
		return len(rows) == 1 && rows[0].Name == "renamed remote-a"
	})
	if session, err := local.reg.Session("moved"); err != nil || session.Name != "work moved" {
		t.Fatalf("local row after remote upsert=%+v err=%v", session, err)
	}
	want := "1 session on vps not shown: conversation moved is also a local session"
	if notice := hostNotice(t, local, record.ID); notice != want {
		t.Fatalf("hosts notice=%q, want %q", notice, want)
	}
	delete(remote.fake.sessions, "moved")
	testkit.Eventually(t, "notice cleared once the host stops serving the session", 10*time.Second, func() bool {
		remote.daemon.discoverCatalog(context.Background())
		hostsNotice, snapshotNotice := hostNotices(t, local, record.ID)
		return hostsNotice == "" && snapshotNotice == ""
	})
	if session, err := local.reg.Session("moved"); err != nil || session.Name != "work moved" {
		t.Fatalf("local row after host removal=%+v err=%v", session, err)
	}
}

func hostNotice(t *testing.T, node *federationNode, hostID string) string {
	t.Helper()
	hostsNotice, snapshotNotice := hostNotices(t, node, hostID)
	if snapshotNotice != hostsNotice {
		t.Fatalf("snapshot notice=%q, hosts API notice=%q", snapshotNotice, hostsNotice)
	}
	return hostsNotice
}

func hostNotices(t *testing.T, node *federationNode, hostID string) (string, string) {
	t.Helper()
	response := node.request(t, http.MethodGet, "/api/v1/hosts", nil)
	var listing struct {
		Hosts []hostView `json:"hosts"`
	}
	if err := json.Unmarshal(response.Body.Bytes(), &listing); err != nil {
		t.Fatalf("hosts status=%d body=%s", response.Code, response.Body.String())
	}
	notice := ""
	for _, host := range listing.Hosts {
		if host.ID == hostID {
			notice = host.Notice
		}
	}
	snapshot := node.request(t, http.MethodGet, "/api/v1/snapshot?fresh=1", nil)
	var state struct {
		Daemon struct {
			Hosts []dashboardHostHealth `json:"hosts"`
		} `json:"daemon"`
	}
	if err := json.Unmarshal(snapshot.Body.Bytes(), &state); err != nil {
		t.Fatalf("snapshot status=%d body=%s", snapshot.Code, snapshot.Body.String())
	}
	for _, host := range state.Daemon.Hosts {
		if host.ID == hostID {
			return notice, host.Notice
		}
	}
	t.Fatalf("snapshot hosts=%+v missing %s", state.Daemon.Hosts, hostID)
	return "", ""
}

func TestFederationPairedBothWaysShowsEachSessionOnce(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	laptop := newFederationNode(t, "laptop-a")
	vps := newFederationNode(t, "vps-a", "vps-b")
	laptop.serve(t, nil)
	vps.serve(t, nil)
	roots := testRoots(laptop.server)
	laptop.start(t, roots)
	vps.start(t, roots)
	vpsRecord := laptop.pair(t, vps, "vps")
	laptopRecord := vps.pair(t, laptop, "laptop")
	testkit.Eventually(t, "both mirrors", 10*time.Second, func() bool {
		return len(sessionsOf(laptop.snapshot(t), vpsRecord.ID)) == 2 && len(sessionsOf(vps.snapshot(t), laptopRecord.ID)) == 1
	})
	time.Sleep(300 * time.Millisecond)
	for name, node := range map[string]*federationNode{"laptop": laptop, "vps": vps} {
		seen := map[string]int{}
		for _, session := range node.snapshot(t).Sessions {
			seen[session.ID]++
			if strings.Count(session.ID, hosts.Separator) > 1 {
				t.Fatalf("%s re-exported a mirrored row: %s", name, session.ID)
			}
		}
		for id, count := range seen {
			if count != 1 {
				t.Fatalf("%s shows %s %d times", name, id, count)
			}
		}
		if len(seen) != 3 {
			t.Fatalf("%s shows %d sessions: %v", name, len(seen), seen)
		}
	}
}

func TestFederationUnreachableHostKeepsRowsAndDeliversHeldSendOnce(t *testing.T) {
	local, remote, record := pairedFederation(t)
	port := remote.server.Listener.Addr().(*net.TCPAddr).Port
	remote.stop()
	testkit.Eventually(t, "rows marked unavailable", 10*time.Second, func() bool {
		rows := sessionsOf(local.snapshot(t), record.ID)
		return len(rows) == 2 && rows[0].Host.State == hostStateUnreachable && strings.Contains(rows[0].UnavailableReason, "host vps is unreachable") && rows[0].Freshness != nil && rows[0].Freshness.Stale
	})
	qualified := hosts.Qualify(record.ID, "remote-a")
	resolved := local.request(t, http.MethodGet, "/api/v1/resolve?scope=remote&target=remote-a", nil)
	if !strings.Contains(resolved.Body.String(), qualified) {
		t.Fatalf("unreachable resolve body=%s", resolved.Body.String())
	}
	read := local.request(t, http.MethodGet, "/api/v1/session-metadata?id="+url.QueryEscape(qualified), nil)
	if read.Code != http.StatusServiceUnavailable || !strings.Contains(read.Body.String(), "Host vps is unreachable") {
		t.Fatalf("read while down status=%d body=%s", read.Code, read.Body.String())
	}
	steer := local.request(t, http.MethodPost, "/api/v1/actions", map[string]string{"action": "steer", "sessionId": qualified, "message": "now"})
	if steer.Code != http.StatusServiceUnavailable {
		t.Fatalf("steer while down status=%d body=%s", steer.Code, steer.Body.String())
	}
	send := local.request(t, http.MethodPost, "/api/v1/actions", map[string]string{"action": "send", "sessionId": qualified, "message": "held for vps"})
	if send.Code != http.StatusOK || !strings.Contains(send.Body.String(), `"evidence":"queued"`) {
		t.Fatalf("send while down status=%d body=%s", send.Code, send.Body.String())
	}
	if got := remote.fake.delivered(); len(got) != 0 {
		t.Fatalf("delivered while down: %v", got)
	}
	listener, err := net.Listen("tcp", fmt.Sprintf("127.0.0.1:%d", port))
	if err != nil {
		t.Fatal(err)
	}
	remote.serve(t, listener)
	testkit.Eventually(t, "held send delivered", 10*time.Second, func() bool { return len(remote.fake.delivered()) == 1 })
	testkit.Eventually(t, "rows available again", 10*time.Second, func() bool {
		rows := sessionsOf(local.snapshot(t), record.ID)
		return len(rows) == 2 && rows[0].UnavailableReason == "" && rows[0].Host.State == hostStateConnected
	})
	host, _ := local.daemon.pairedHost(record.ID)
	local.daemon.drainHostDeliveries(context.Background(), host)
	if got := remote.fake.delivered(); len(got) != 1 || got[0] != surface.CLILabel+"held for vps" {
		t.Fatalf("remote delivered=%v", got)
	}
	queue, err := local.reg.ListQueue(true, nil)
	if err != nil || len(queue) != 1 || queue[0].Status != "delivered" {
		t.Fatalf("queue=%+v err=%v", queue, err)
	}
}

func mirroredQueueCount(t *testing.T, node *federationNode, id string) int {
	t.Helper()
	for _, session := range node.snapshot(t).Sessions {
		if session.ID == id {
			return session.QueueCount
		}
	}
	return -1
}

func TestFederationQueueCountsCombineHostAndHeldWork(t *testing.T) {
	local, remote, record := pairedFederation(t)
	qualified := hosts.Qualify(record.ID, "remote-a")
	if err := remote.reg.QueueMessage("remote-a", "queued on vps"); err != nil {
		t.Fatal(err)
	}
	remote.daemon.publishCatalogPresence()
	testkit.Eventually(t, "remote queue mirrored", 10*time.Second, func() bool { return mirroredQueueCount(t, local, qualified) == 1 })
	remote.stop()
	testkit.Eventually(t, "rows marked unavailable", 10*time.Second, func() bool {
		rows := sessionsOf(local.snapshot(t), record.ID)
		return len(rows) == 2 && rows[0].UnavailableReason != ""
	})
	if got := mirroredQueueCount(t, local, qualified); got != 1 {
		t.Fatalf("queue count after marking down=%d", got)
	}
	send := local.request(t, http.MethodPost, "/api/v1/actions", map[string]string{"action": "send", "sessionId": qualified, "message": "held for vps"})
	if send.Code != http.StatusOK || !strings.Contains(send.Body.String(), `"evidence":"queued"`) {
		t.Fatalf("send while down status=%d body=%s", send.Code, send.Body.String())
	}
	state := local.snapshot(t)
	if got := mirroredQueueCount(t, local, qualified); got != 2 {
		t.Fatalf("queue count with held send=%d", got)
	}
	if len(state.Queue) != 1 || state.Queue[0].SessionID != qualified || state.Queue[0].HeldBy != registry.QueueHeldHostUnreachable {
		t.Fatalf("queue rows=%+v", state.Queue)
	}
	window, err := local.reg.CatalogEventsAfter(0, 10000)
	if err != nil {
		t.Fatal(err)
	}
	latest := -1
	for _, event := range window.Events {
		if event.Type != "session.upserted" || event.EntityID != qualified {
			continue
		}
		var payload struct {
			Session dashboardSession `json:"session"`
		}
		if err := json.Unmarshal(event.Payload, &payload); err != nil {
			t.Fatal(err)
		}
		latest = payload.Session.QueueCount
	}
	if latest != 2 {
		t.Fatalf("latest catalog queue count=%d", latest)
	}
}

func TestFederationLostAnswerStaysUnknownAndReplaysByKey(t *testing.T) {
	local, remote, record := pairedFederation(t)
	qualified := hosts.Qualify(record.ID, "remote-a")
	remote.gate.drops.Store(everyAnswer)
	send := local.request(t, http.MethodPost, "/api/v1/actions", map[string]string{"action": "send", "sessionId": qualified, "message": "exactly once"})
	if send.Code != http.StatusOK || !strings.Contains(send.Body.String(), `"evidence":"unknown"`) {
		t.Fatalf("lost answer status=%d body=%s", send.Code, send.Body.String())
	}
	remote.gate.drops.Store(0)
	if got := remote.fake.delivered(); len(got) != 1 {
		t.Fatalf("remote delivered=%v", got)
	}
	host, _ := local.daemon.pairedHost(record.ID)
	local.daemon.drainHostDeliveries(context.Background(), host)
	local.daemon.drainHostDeliveries(context.Background(), host)
	if got := remote.fake.delivered(); len(got) != 1 {
		t.Fatalf("replay produced another turn: %v", got)
	}
	queue, err := local.reg.ListQueue(true, nil)
	if err != nil || len(queue) != 1 || queue[0].Status != "delivered" {
		t.Fatalf("queue=%+v err=%v", queue, err)
	}
}

func TestFederationTruncatedAnswerStaysUnknownAndReplaysByKey(t *testing.T) {
	local, remote, record := pairedFederation(t)
	qualified := hosts.Qualify(record.ID, "remote-a")
	remote.gate.truncate.Store(1)
	send := local.request(t, http.MethodPost, "/api/v1/actions", map[string]string{"action": "send", "sessionId": qualified, "message": "cut short"})
	if send.Code != http.StatusOK || !strings.Contains(send.Body.String(), `"evidence":"unknown"`) || !strings.Contains(send.Body.String(), `"status":"submitted"`) {
		t.Fatalf("truncated answer status=%d body=%s", send.Code, send.Body.String())
	}
	host, _ := local.daemon.pairedHost(record.ID)
	local.daemon.drainHostDeliveries(context.Background(), host)
	local.daemon.drainHostDeliveries(context.Background(), host)
	if got := remote.fake.delivered(); len(got) != 1 || got[0] != surface.CLILabel+"cut short" {
		t.Fatalf("remote delivered=%v", got)
	}
	queue, err := local.reg.ListQueue(true, nil)
	if err != nil || len(queue) != 1 || queue[0].Status != "delivered" {
		t.Fatalf("queue after replay=%+v err=%v", queue, err)
	}
}

func TestFederationProxyAnswerWithDaemonDownHoldsSendAsUnknown(t *testing.T) {
	local, remote, record := pairedFederation(t)
	qualified := hosts.Qualify(record.ID, "remote-a")
	remote.gate.proxyDown.Store(true)
	send := local.request(t, http.MethodPost, "/api/v1/actions", map[string]string{"action": "send", "sessionId": qualified, "message": "behind the proxy"})
	if send.Code != http.StatusOK || !strings.Contains(send.Body.String(), `"evidence":"unknown"`) || !strings.Contains(send.Body.String(), `"status":"submitted"`) {
		t.Fatalf("proxy answer status=%d body=%s", send.Code, send.Body.String())
	}
	read := local.request(t, http.MethodGet, "/api/v1/session-metadata?id="+url.QueryEscape(qualified), nil)
	if read.Code != http.StatusServiceUnavailable || !strings.Contains(read.Body.String(), "host_unreachable") || !strings.Contains(read.Body.String(), "no Agenthail daemon answered") {
		t.Fatalf("read status=%d body=%s", read.Code, read.Body.String())
	}
	if !strings.Contains(read.Body.String(), `"host":"`+record.ID+`"`) {
		t.Fatalf("a relayed failure does not name the computer it could not reach: %s", read.Body.String())
	}
	if got := remote.fake.delivered(); len(got) != 0 {
		t.Fatalf("remote delivered while down: %v", got)
	}
	host, _ := local.daemon.pairedHost(record.ID)
	local.daemon.drainHostDeliveries(context.Background(), host)
	queue, err := local.reg.ListQueue(true, nil)
	if err != nil || len(queue) != 1 || queue[0].Status != "inflight" {
		t.Fatalf("held while down queue=%+v err=%v", queue, err)
	}
	remote.gate.proxyDown.Store(false)
	awaitReplayed(t, local, remote, host, "behind the proxy")
	queue, err = local.reg.ListQueue(true, nil)
	if err != nil || len(queue) != 1 || queue[0].Status != "delivered" {
		t.Fatalf("queue=%+v err=%v", queue, err)
	}
}

func TestFederationUnconfirmedSendRetriesByReplayingItsKey(t *testing.T) {
	local, remote, record := pairedFederation(t)
	qualified := hosts.Qualify(record.ID, "remote-a")
	remote.gate.proxyDown.Store(true)
	send := local.request(t, http.MethodPost, "/api/v1/actions", map[string]string{"action": "send", "sessionId": qualified, "message": "retry me"})
	if send.Code != http.StatusOK || !strings.Contains(send.Body.String(), `"evidence":"unknown"`) {
		t.Fatalf("send status=%d body=%s", send.Code, send.Body.String())
	}
	queue, err := local.reg.ListQueue(true, nil)
	if err != nil || len(queue) != 1 {
		t.Fatalf("queue=%+v err=%v", queue, err)
	}
	id := queue[0].ID
	if err := local.reg.DeadLetterUnknown(id, errors.New("host vps has not confirmed the message")); err != nil {
		t.Fatal(err)
	}
	ask := deliveryAskByRef(t, local.reg, fmt.Sprintf("queue:%d:dead", id))
	retry := local.request(t, http.MethodPost, "/api/v1/actions", map[string]any{"action": "respond", "sessionId": ask.SessionID, "requestId": ask.ID, "decision": map[string]any{"choices": []string{"retry"}}})
	if retry.Code != http.StatusOK {
		t.Fatalf("retry status=%d body=%s", retry.Code, retry.Body.String())
	}
	// The retry wakes the host's delivery loop, which may already be trying it.
	if item, err := local.reg.QueueItem(id, nil); err != nil || !(item.Status == "pending" && item.HeldBy == registry.QueueHeldHostUnreachable || item.Status == "inflight") {
		t.Fatalf("retried item=%+v err=%v", item, err)
	}
	remote.gate.proxyDown.Store(false)
	host, _ := local.daemon.pairedHost(record.ID)
	awaitReplayed(t, local, remote, host, "retry me")
	if item, err := local.reg.QueueItem(id, nil); err != nil || item.Status != "delivered" {
		t.Fatalf("replayed item=%+v err=%v", item, err)
	}
}

func TestAHeldSendThatDiesAsksItsSender(t *testing.T) {
	local, remote, record := pairedFederation(t)
	qualified := hosts.Qualify(record.ID, "remote-a")
	remote.gate.proxyDown.Store(true)
	for _, test := range []struct {
		name      string
		author    string
		send      func(body string) int
		sessionID string
		routedTo  string
	}{
		{"an agent", "", func(body string) int {
			return local.daemon.performAction(t.Context(), sessionPrincipal("local-a"), actionFormatAPIv1, []byte(body), "agent").Status
		}, "local-a", "local-a"},
		{"the person", "person", func(body string) int {
			return local.request(t, http.MethodPost, "/api/v1/actions", json.RawMessage(body)).Code
		}, "remote-a", registry.AskToPerson},
	} {
		t.Run(test.name, func(t *testing.T) {
			body := fmt.Sprintf(`{"action":"send","sessionId":%q,"message":"from %s","author":%q}`, qualified, test.name, test.author)
			if code := test.send(body); code != http.StatusOK {
				t.Fatalf("send status=%d", code)
			}
			var id int64
			queue, _ := local.reg.ListQueue(true, nil)
			for _, item := range queue {
				if item.Message == "from "+test.name {
					id = item.ID
				}
			}
			if err := local.reg.DeadLetterUnknown(id, errors.New("host vps has not confirmed the message")); err != nil {
				t.Fatal(err)
			}
			ask := deliveryAskByRef(t, local.reg, fmt.Sprintf("queue:%d:dead", id))
			if ask.SessionID != test.sessionID || ask.RoutedTo != test.routedTo {
				t.Fatalf("ask on %s routed to %s, want on %s routed to %s", ask.SessionID, ask.RoutedTo, test.sessionID, test.routedTo)
			}
		})
	}
}

func TestFederationRevokedTokenMarksHostUnauthorized(t *testing.T) {
	local, remote, record := pairedFederation(t)
	devices, err := remote.reg.ListDevices(false)
	if err != nil || len(devices) != 1 {
		t.Fatalf("devices=%+v err=%v", devices, err)
	}
	if err := remote.reg.RevokeDevice(devices[0].ID); err != nil {
		t.Fatal(err)
	}
	host, _ := local.daemon.pairedHost(record.ID)
	host.cancel()
	if err := local.daemon.attachHost(record); err != nil {
		t.Fatal(err)
	}
	testkit.Eventually(t, "unauthorized host", 10*time.Second, func() bool {
		rows := sessionsOf(local.snapshot(t), record.ID)
		return len(rows) == 2 && rows[0].Host.State == hostStateUnauthorized && strings.Contains(rows[0].UnavailableReason, "pair it again")
	})
}

func TestFederationRemoveWaitsForInFlightReconcile(t *testing.T) {
	local, remote, record := pairedFederation(t)
	hold := &snapshotHold{release: make(chan struct{})}
	remote.gate.snapshots.Store(hold)
	if err := local.daemon.attachHost(record); err != nil {
		t.Fatal(err)
	}
	testkit.Eventually(t, "reconcile fetching a snapshot", 10*time.Second, func() bool { return hold.waiting.Load() > 0 })
	local.daemon.catalog.mu.Lock()
	remote.gate.snapshots.Store(nil)
	close(hold.release)
	time.Sleep(100 * time.Millisecond)
	removed := make(chan *httptest.ResponseRecorder, 1)
	go func() {
		removed <- local.request(t, http.MethodDelete, "/api/v1/hosts", map[string]string{"host": "vps"})
	}()
	time.Sleep(100 * time.Millisecond)
	local.daemon.catalog.mu.Unlock()
	select {
	case response := <-removed:
		if response.Code != http.StatusOK {
			t.Fatalf("remove status=%d body=%s", response.Code, response.Body.String())
		}
	case <-time.After(10 * time.Second):
		t.Fatal("remove did not return")
	}
	time.Sleep(200 * time.Millisecond)
	if rows, err := local.reg.HostCatalogRows(record.ID); err != nil || len(rows) != 0 {
		t.Fatalf("rows after remove=%+v err=%v", rows, err)
	}
	if _, err := local.reg.Host(record.ID); err == nil {
		t.Fatal("host still paired after remove")
	}
	if rows := sessionsOf(local.snapshot(t), record.ID); len(rows) != 0 {
		t.Fatalf("snapshot rows after remove=%+v", rows)
	}
}

func TestFederationAppliesRemoteCatalogEventsIncrementally(t *testing.T) {
	local, remote, record := pairedFederation(t)
	remote.fake.mu.Lock()
	session := remote.fake.sessions["remote-a"]
	session.Status = surface.StatusBusy
	remote.fake.sessions["remote-a"] = session
	delete(remote.fake.sessions, "remote-b")
	remote.fake.mu.Unlock()
	remote.daemon.discoverCatalog(context.Background())
	remote.daemon.discoverCatalog(context.Background())
	qualified := hosts.Qualify(record.ID, "remote-a")
	testkit.Eventually(t, "busy status and removal mirrored", 10*time.Second, func() bool {
		rows := sessionsOf(local.snapshot(t), record.ID)
		return len(rows) == 1 && rows[0].ID == qualified && rows[0].Status == surface.StatusBusy
	})
}

// renameRemote renames one of the remote host's sessions and publishes it.
func renameRemote(remote *federationNode, id, name string) {
	remote.fake.mu.Lock()
	session := remote.fake.sessions[id]
	session.Name = name
	remote.fake.sessions[id] = session
	remote.fake.mu.Unlock()
	remote.daemon.discoverCatalog(context.Background())
}

func mirroredName(t *testing.T, local *federationNode, hostID, id string) string {
	for _, row := range sessionsOf(local.snapshot(t), hostID) {
		if row.ID == hosts.Qualify(hostID, id) {
			return row.Name
		}
	}
	return ""
}

func TestAnEventTheMirrorCannotReadIsRepairedFromASnapshotAndARepeatBacksOff(t *testing.T) {
	local, remote, record := pairedWithUncompressedHost(t, func(f *federation) { f.retryMin = time.Hour })
	served := remote.gate.snapshotsServed.Load()
	renameRemote(remote, "remote-a", "unreadable 1")
	testkit.Eventually(t, "the rename the mirror could not read reaches it through a snapshot", 10*time.Second, func() bool {
		return mirroredName(t, local, record.ID, "remote-a") == "unreadable 1"
	})
	if got := remote.gate.snapshotsServed.Load() - served; got != 1 {
		t.Fatalf("snapshots after one unreadable event = %d, want 1", got)
	}
	ended := remote.gate.streamsEnded.Load()
	renameRemote(remote, "remote-a", "unreadable 2")
	testkit.Eventually(t, "the follower drops the stream at the second unreadable event", 10*time.Second, func() bool {
		return remote.gate.streamsEnded.Load() > ended
	})
	time.Sleep(300 * time.Millisecond)
	if got := remote.gate.snapshotsServed.Load() - served; got != 1 {
		t.Fatalf("snapshots after two unreadable events in a row = %d, want 1: the repeat waits out the backoff", got)
	}
	if got := mirroredName(t, local, record.ID, "remote-a"); got != "unreadable 1" {
		t.Fatalf("mirrored name = %q, want the first rename until the backoff ends", got)
	}
}

func TestAMirrorWriteThatFailsIsRepairedFromASnapshot(t *testing.T) {
	local, remote, record := pairedFederation(t)
	if _, err := local.reg.WriteDB().Exec(`CREATE TRIGGER fail_mirror BEFORE INSERT ON catalog_sessions WHEN NEW.session_id='remote-a' BEGIN SELECT RAISE(ABORT, 'injected mirror failure'); END`); err != nil {
		t.Fatal(err)
	}
	hold := &snapshotHold{release: make(chan struct{})}
	remote.gate.snapshots.Store(hold)
	renameRemote(remote, "remote-a", "renamed")
	testkit.Eventually(t, "the mirror asks for a snapshot after its write fails", 10*time.Second, func() bool { return hold.waiting.Load() > 0 })
	if _, err := local.reg.WriteDB().Exec(`DROP TRIGGER fail_mirror`); err != nil {
		t.Fatal(err)
	}
	remote.gate.snapshots.Store(nil)
	close(hold.release)
	testkit.Eventually(t, "the rename mirrored from the snapshot", 10*time.Second, func() bool {
		return mirroredName(t, local, record.ID, "remote-a") == "renamed"
	})
}

func TestFederationCreatesSessionOnRemoteHost(t *testing.T) {
	local, remote, record := pairedFederation(t)
	response := local.request(t, http.MethodPost, "/api/v1/actions", map[string]string{"action": "session-create", "host": "vps", "surface": "codex", "message": "start remotely", "cwd": t.TempDir()})
	if response.Code != http.StatusOK && response.Code != http.StatusCreated {
		t.Fatalf("create status=%d body=%s", response.Code, response.Body.String())
	}
	if !strings.Contains(response.Body.String(), hosts.Qualify(record.ID, "started")) {
		t.Fatalf("create response is not host-qualified: %s", response.Body.String())
	}
	if len(remote.fake.startOptions) != 1 || len(local.fake.startOptions) != 0 {
		t.Fatalf("remote starts=%d local starts=%d", len(remote.fake.startOptions), len(local.fake.startOptions))
	}
}

func TestFederationRelaysRemoteSessionStream(t *testing.T) {
	local, remote, record := pairedFederation(t)
	if _, _, err := remote.reg.AppendSessionJournalEntry(registry.SessionJournalEntry{SessionID: "remote-a", Kind: "text", ProviderKey: "m1", Payload: []byte(`{"itemId":"m1","version":1,"op":"upsert","kind":"text","role":"assistant","body":"from vps"}`), ObservedAt: time.Now()}, registry.SessionJournalRetention{Count: 8, Bytes: 4096}); err != nil {
		t.Fatal(err)
	}
	server := httptest.NewServer(local.handler)
	t.Cleanup(func() {
		server.CloseClientConnections()
		server.Close()
	})
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	request, _ := http.NewRequestWithContext(ctx, http.MethodGet, server.URL+"/api/v1/session-stream?id="+url.QueryEscape(hosts.Qualify(record.ID, "remote-a")), nil)
	request.Header.Set("Authorization", "Bearer "+dashboardTestToken)
	response, err := http.DefaultClient.Do(request)
	if err != nil {
		t.Fatal(err)
	}
	defer response.Body.Close()
	if response.StatusCode != http.StatusOK {
		body, _ := io.ReadAll(response.Body)
		t.Fatalf("stream status=%d body=%s", response.StatusCode, body)
	}
	reader := bufio.NewReader(response.Body)
	for {
		line, err := reader.ReadString('\n')
		if err != nil {
			t.Fatalf("stream ended before the remote entry: %v", err)
		}
		if strings.HasPrefix(line, "data: ") {
			if !strings.Contains(line, `"sessionId":"`+hosts.Qualify(record.ID, "remote-a")+`"`) || !strings.Contains(line, "from vps") {
				t.Fatalf("stream entry=%s", line)
			}
			return
		}
	}
}

func TestFederationLocalQualifierNeverReachesARemoteOwnedSession(t *testing.T) {
	local, _, record := pairedFederation(t)
	identity := local.daemon.hostIdentity()
	for _, ref := range []string{identity.ID + "::remote-a", identity.Name + "::remote-a"} {
		read := local.request(t, http.MethodGet, "/api/v1/session-metadata?id="+url.QueryEscape(ref), nil)
		if read.Code != http.StatusConflict || !strings.Contains(read.Body.String(), "session_owned") {
			t.Fatalf("%s read status=%d body=%s", ref, read.Code, read.Body.String())
		}
		send := local.request(t, http.MethodPost, "/api/v1/actions", map[string]string{"action": "send", "sessionId": ref, "message": "wrong transport"})
		if send.Code != http.StatusConflict || !strings.Contains(send.Body.String(), "session_owned") {
			t.Fatalf("%s send status=%d body=%s", ref, send.Code, send.Body.String())
		}
	}
	scoped := local.request(t, http.MethodGet, "/api/v1/session-metadata?id=remote-a&host="+url.QueryEscape(identity.Name), nil)
	if scoped.Code != http.StatusConflict || !strings.Contains(scoped.Body.String(), "host_mismatch") {
		t.Fatalf("local host field status=%d body=%s", scoped.Code, scoped.Body.String())
	}
	if got := local.fake.delivered(); len(got) != 0 {
		t.Fatalf("local adapter reached: %v", got)
	}
	if owner, err := local.reg.SessionHost("remote-a"); err != nil || owner != record.ID {
		t.Fatalf("owner=%q err=%v", owner, err)
	}
}

func TestFederationRenameRacesReadsAndLocalRouting(t *testing.T) {
	local, _, _ := pairedFederation(t)
	var wg sync.WaitGroup
	stop := make(chan struct{})
	for _, target := range []string{"/api/v1/version", "/api/v1/snapshot", "/api/v1/host"} {
		wg.Add(1)
		go func(target string) {
			defer wg.Done()
			for {
				select {
				case <-stop:
					return
				default:
				}
				if response := local.request(t, http.MethodGet, target, nil); response.Code != http.StatusOK {
					t.Errorf("%s status=%d", target, response.Code)
					return
				}
			}
		}(target)
	}
	wg.Add(1)
	go func() {
		defer wg.Done()
		for {
			select {
			case <-stop:
				return
			default:
			}
			identity := local.daemon.hostIdentity()
			response := local.request(t, http.MethodGet, "/api/v1/session-metadata?id="+url.QueryEscape(identity.ID+"::local-a"), nil)
			if response.Code != http.StatusOK {
				t.Errorf("local-qualified read status=%d body=%s", response.Code, response.Body.String())
				return
			}
		}
	}()
	for index := 0; index < 20; index++ {
		response := local.request(t, http.MethodPut, "/api/v1/host", map[string]string{"name": fmt.Sprintf("laptop-%d", index)})
		if response.Code != http.StatusOK {
			t.Fatalf("rename status=%d body=%s", response.Code, response.Body.String())
		}
	}
	close(stop)
	wg.Wait()
	if name := local.daemon.hostIdentity().Name; name != "laptop-19" {
		t.Fatalf("name=%q", name)
	}
}

// The launching closures are on the stack from creation, so a loop not yet
// scheduled still counts. A detached loop has signalled host.done before its
// goroutine returns, so the count settles rather than drops at once.
func waitHostLoops(t *testing.T, when string, want int) {
	t.Helper()
	testkit.Eventually(t, fmt.Sprintf("%d host loops %s", want, when), 5*time.Second, func() bool {
		buffer := make([]byte, 1<<22)
		return strings.Count(string(buffer[:runtime.Stack(buffer, true)]), "daemon.(*Daemon).attachHostLocked.func") == want
	})
}

func TestFederationOverlappingAttachesLeaveOneLoopPairAndRemoveStopsIt(t *testing.T) {
	local, _, record := pairedFederation(t)
	var wg sync.WaitGroup
	for index := 0; index < 8; index++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			if err := local.daemon.attachHost(record); err != nil {
				t.Error(err)
			}
		}()
	}
	wg.Wait()
	waitHostLoops(t, "after overlapping attaches", 4)
	response := local.request(t, http.MethodDelete, "/api/v1/hosts", map[string]string{"host": "vps"})
	if response.Code != http.StatusOK {
		t.Fatalf("remove status=%d body=%s", response.Code, response.Body.String())
	}
	waitHostLoops(t, "after remove", 0)
	if _, found := local.daemon.pairedHost(record.ID); found {
		t.Fatal("removed host still routed")
	}
	if rows, err := local.reg.HostCatalogRows(record.ID); err != nil || len(rows) != 0 {
		t.Fatalf("rows after remove=%+v err=%v", rows, err)
	}
}

func TestFederationAttachAfterRemovalIsRefused(t *testing.T) {
	local, _, record := pairedFederation(t)
	response := local.request(t, http.MethodDelete, "/api/v1/hosts", map[string]string{"host": "vps"})
	if response.Code != http.StatusOK {
		t.Fatalf("remove status=%d body=%s", response.Code, response.Body.String())
	}
	if err := local.daemon.attachHost(record); err == nil {
		t.Fatal("attached a host that is no longer paired")
	}
	if _, found := local.daemon.pairedHost(record.ID); found {
		t.Fatal("unpaired host routed")
	}
	waitHostLoops(t, "for an unpaired host", 0)
}

func TestFederationShowsARemoteConversationsHoldersAndForwardsThePick(t *testing.T) {
	local, remote, record := pairedFederation(t)
	remote.fake.mu.Lock()
	shared := remote.fake.sessions["remote-a"]
	shared.Holders = []surface.Holder{{PID: 4101, TTY: "pts/1", Status: surface.StatusIdle}, {PID: 4102, Status: surface.StatusBusy}}
	remote.fake.sessions["remote-a"] = shared
	remote.fake.mu.Unlock()
	remote.daemon.discoverCatalog(context.Background())
	qualified := hosts.Qualify(record.ID, "remote-a")
	testkit.Eventually(t, "the remote holders mirrored", 10*time.Second, func() bool {
		for _, session := range sessionsOf(local.snapshot(t), record.ID) {
			if session.ID == qualified {
				return len(session.Holders) == 2 && session.Holders[0].PID == 4101 && session.Holders[0].TTY == "pts/1" && session.Holders[1].PID == 4102
			}
		}
		return false
	})
	// The paired host's own adapter judges the pick; this fake is not a Claude
	// surface, so its refusal shows the pid arrived there.
	hold := &snapshotHold{release: make(chan struct{})}
	remote.gate.actions.Store(hold)
	answered := make(chan *httptest.ResponseRecorder, 1)
	go func() {
		answered <- local.request(t, http.MethodPost, "/api/v1/actions", map[string]any{"action": "send", "sessionId": qualified, "message": "to one terminal", "pid": 4102, "pidStartedAt": 1})
	}()
	testkit.Eventually(t, "the pick to reach the paired host", 10*time.Second, func() bool { return hold.waiting.Load() == 1 })
	remote.gate.actions.Store(nil)
	close(hold.release)
	picked := <-answered
	if picked.Code != http.StatusConflict || !strings.Contains(picked.Body.String(), "pid names a Claude process") {
		t.Fatalf("picked send status=%d body=%s, want the paired host to judge the pid", picked.Code, picked.Body.String())
	}
	if got := remote.fake.delivered(); len(got) != 0 {
		t.Fatalf("a pick the paired host refused was delivered: %v", got)
	}
}

func TestAPairedHostReportsTheBuildItRuns(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	remote := newFederationNode(t, "remote-a")
	remote.daemon.SetBuild(buildinfo.Identity{Version: "v0.2.68", Revision: "e387b0d87b52f557"})
	remote.serve(t, nil)
	local := newFederationNode(t, "local-a")
	local.start(t, testRoots(remote.server))
	record := local.pair(t, remote, "vps")
	testkit.Eventually(t, "the host's build reported", 10*time.Second, func() bool {
		for _, host := range local.daemon.hostSummaries() {
			if host.ID == record.ID && host.Build != nil {
				return host.Build.Version == "v0.2.68" && host.Build.Revision == "e387b0d87b52f557"
			}
		}
		return false
	})
}

func TestFederationPagesARemoteSessionsSubagentsAndPassesAnOlderHostsListThrough(t *testing.T) {
	local, remote, record := pairedFederation(t)
	now := time.Now()
	remote.fake.mu.Lock()
	for index := range 12 {
		remote.fake.subagents = append(remote.fake.subagents, surface.ClaudeSubagentLink{ParentSessionID: "remote-a", AgentID: fmt.Sprintf("agent-%02d", index), Working: index >= 10, LastActive: now.Add(-time.Duration(index) * time.Minute), TranscriptPath: fmt.Sprintf("/tmp/agent-%02d.jsonl", index)})
	}
	remote.fake.mu.Unlock()
	qualified := hosts.Qualify(record.ID, "remote-a")
	read := func(query string) (ids []string, total *int) {
		t.Helper()
		response := local.request(t, http.MethodGet, "/api/v1/session-metadata?id="+url.QueryEscape(qualified)+query, nil)
		if response.Code != http.StatusOK {
			t.Fatalf("metadata%s status=%d body=%s", query, response.Code, response.Body.String())
		}
		var body struct {
			Links []surface.ClaudeSubagentLink `json:"claudeSubagents"`
			Total *int                         `json:"claudeSubagentsTotal"`
		}
		if err := json.Unmarshal(response.Body.Bytes(), &body); err != nil {
			t.Fatal(err)
		}
		for _, link := range body.Links {
			ids = append(ids, link.AgentID)
		}
		return ids, body.Total
	}
	ids, total := read("")
	want := []string{"agent-10", "agent-11", "agent-00", "agent-01", "agent-02", "agent-03", "agent-04", "agent-05", "agent-06", "agent-07"}
	if !reflect.DeepEqual(ids, want) || total == nil || *total != 12 {
		t.Fatalf("paged ids=%v total=%v, want %v of 12", ids, total, want)
	}
	if ids, total := read("&subagents=all"); len(ids) != 12 || ids[11] != "agent-09" || total == nil || *total != 12 {
		t.Fatalf("all ids=%v total=%v", ids, total)
	}

	legacy := `{"sessionId":"remote-a","claudeSubagents":[{"parentSessionId":"remote-a","agentId":"old-1","depth":0,"working":false,"transcriptPath":"/tmp/old-1.jsonl"},{"parentSessionId":"remote-a","agentId":"old-2","depth":0,"working":true,"transcriptPath":"/tmp/old-2.jsonl"}]}`
	remote.gate.legacyMetadata.Store(&legacy)
	for _, query := range []string{"", "&subagents=all"} {
		if ids, total := read(query); !reflect.DeepEqual(ids, []string{"old-1", "old-2"}) || total != nil {
			t.Fatalf("older host%s ids=%v total=%v, want its list unchanged and no total", query, ids, total)
		}
	}
}

func TestRemoteResolveThatRunsOutOfTimeIsAnErrorNotAMirroredMiss(t *testing.T) {
	original := apiResolveTimeout
	apiResolveTimeout = 300 * time.Millisecond
	t.Cleanup(func() { apiResolveTimeout = original })
	local, remote, _ := pairedFederation(t)
	remote.fake.resolveStalls = true
	resolved := local.request(t, http.MethodGet, "/api/v1/resolve?scope=remote&target=uncatalogued-thread", nil)
	var answer resolveResponse
	if err := json.Unmarshal(resolved.Body.Bytes(), &answer); err != nil || len(answer.Errors) != 1 || len(answer.Matches) != 0 || !strings.Contains(answer.Errors[0], "vps") {
		t.Fatalf("status=%d body=%s", resolved.Code, resolved.Body.String())
	}
}
