package daemon

import (
	"bufio"
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"slices"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/claudesurface"
	"github.com/zm2231/agenthail/internal/testkit"
)

// catalogRecording is every event a device's catalog stream of one host sent
// from the moment it opened.
type catalogRecording struct {
	reg    *registry.Registry
	opened uint64
	mu     sync.Mutex
	events []catalogStreamEnvelope
}

func recordCatalogStream(t *testing.T, node *moveNode) *catalogRecording {
	t.Helper()
	window, err := node.reg.CatalogEventsAfter(0, 1)
	if err != nil {
		t.Fatal(err)
	}
	server := httptest.NewServer(node.handler)
	ctx, cancel := context.WithCancel(context.Background())
	request, err := http.NewRequestWithContext(ctx, http.MethodGet, server.URL+"/api/v1/catalog-events?after="+strconv.FormatUint(window.LatestSeq, 10), nil)
	if err != nil {
		t.Fatal(err)
	}
	request.Header.Set("Authorization", "Bearer "+dashboardTestToken)
	request.AddCookie(browserCookie(t, node.reg))
	response, err := http.DefaultClient.Do(request)
	if err != nil {
		t.Fatal(err)
	}
	if response.StatusCode != http.StatusOK {
		t.Fatalf("catalog stream answered %d", response.StatusCode)
	}
	recording := &catalogRecording{reg: node.reg, opened: window.LatestSeq}
	read := make(chan struct{})
	go func() {
		defer close(read)
		reader := bufio.NewReader(response.Body)
		for {
			line, err := reader.ReadString('\n')
			if err != nil {
				return
			}
			var event catalogStreamEnvelope
			if strings.HasPrefix(line, "data: ") && json.Unmarshal([]byte(strings.TrimPrefix(line, "data: ")), &event) == nil {
				recording.mu.Lock()
				recording.events = append(recording.events, event)
				recording.mu.Unlock()
			}
		}
	}()
	t.Cleanup(func() {
		cancel()
		response.Body.Close()
		<-read
		server.Close()
	})
	return recording
}

// caughtUp waits until the stream has delivered every catalog event the
// host had written when it was called, since the recorder reads the stream
// on its own goroutine.
func (r *catalogRecording) caughtUp(t *testing.T) {
	t.Helper()
	window, err := r.reg.CatalogEventsAfter(0, 1)
	if err != nil {
		t.Fatal(err)
	}
	testkit.Eventually(t, "the catalog stream to deliver every event written", 15*time.Second, func() bool {
		r.mu.Lock()
		defer r.mu.Unlock()
		delivered := r.opened
		if len(r.events) > 0 {
			delivered = r.events[len(r.events)-1].Seq
		}
		return delivered >= window.LatestSeq
	})
}

type streamedSession struct {
	Session *struct {
		ID     string `json:"id"`
		Status string `json:"status"`
		Listed bool   `json:"listed"`
	} `json:"session"`
	SessionID string `json:"sessionId"`
	Reason    string `json:"reason"`
	RekeyedTo string `json:"rekeyedTo"`
}

// conversationEvents are the recorded events of any row of conversation, on
// whichever host it is listed as.
func (r *catalogRecording) conversationEvents(t *testing.T, conversation string) []streamedSession {
	t.Helper()
	r.caughtUp(t)
	r.mu.Lock()
	defer r.mu.Unlock()
	var found []streamedSession
	for _, event := range r.events {
		if event.Type != "session.upserted" && event.Type != "session.removed" {
			continue
		}
		var data streamedSession
		if err := json.Unmarshal(event.Data, &data); err != nil {
			t.Fatalf("event %d: %v", event.Seq, err)
		}
		id := data.SessionID
		if data.Session != nil {
			id = data.Session.ID
		}
		if _, bare, remote := hosts.Split(id); remote {
			id = bare
		}
		if id == conversation {
			found = append(found, data)
		}
	}
	return found
}

// keptListed fails the test if the stream ever took the conversation out of
// the list: a removal that names no row taking its place, or an upsert of a
// row that is not listed.
func keptListed(t *testing.T, host string, recording *catalogRecording, conversation string) {
	t.Helper()
	for _, event := range recording.conversationEvents(t, conversation) {
		if event.Session != nil && !event.Session.Listed {
			t.Errorf("%s's stream sent %s unlisted", host, event.Session.ID)
		}
		if event.Session == nil && event.RekeyedTo == "" {
			t.Errorf("%s's stream removed %s (%s) with no row taking its place", host, event.SessionID, event.Reason)
		}
	}
}

func listsConversation(t *testing.T, node *moveNode, conversation string) bool {
	t.Helper()
	for _, row := range node.snapshot(t).Sessions {
		if row.ID == conversation || strings.HasSuffix(row.ID, "::"+conversation) {
			return true
		}
	}
	return false
}

func inSnapshot(t *testing.T, node *moveNode, id string) bool {
	t.Helper()
	for _, row := range node.snapshot(t).Sessions {
		if row.ID == id {
			return true
		}
	}
	return false
}

// passes runs, on each node, the discovery and presence passes its daemon
// runs on its own, enough times for discovery to count a missing session as
// omitted.
func passes(nodes ...*moveNode) {
	for range catalogOmissionThreshold + 1 {
		for _, node := range nodes {
			node.daemon.discoverCatalog(context.Background())
			node.daemon.publishCatalogPresence()
		}
	}
}

// heldStep holds a target's answer to one of a move's requests until let;
// a refused step then answers that the target refuses the move.
type heldStep struct {
	arrived atomic.Int32
	let     chan struct{}
	once    sync.Once
	refuse  bool
}

func (s *heldStep) release() { s.once.Do(func() { close(s.let) }) }

func holdSteps(steps map[string]*heldStep) func(http.Handler) http.Handler {
	for _, step := range steps {
		step.let = make(chan struct{})
	}
	return func(next http.Handler) http.Handler {
		return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			if step, held := steps[strings.TrimPrefix(r.URL.Path, "/api/v1/session-move/")]; held {
				step.arrived.Add(1)
				<-step.let
				if step.refuse {
					w.Header().Set(hosts.ResponseHeader, "1")
					writeAPIError(w, http.StatusConflict, "move_refused", "the files did not arrive whole")
					return
				}
			}
			next.ServeHTTP(w, r)
		})
	}
}

// releaseSteps lets every held step go when the test ends, before the
// target's server closes and waits for the requests it holds.
func releaseSteps(t *testing.T, steps ...*heldStep) {
	t.Cleanup(func() {
		for _, step := range steps {
			step.release()
		}
	})
}

func reachStep(t *testing.T, step *heldStep, name string) {
	t.Helper()
	testkit.Eventually(t, "the move's "+name+" to reach the target", 10*time.Second, func() bool { return step.arrived.Load() > 0 })
}

func statusRefresh(t *testing.T, node *moveNode, conversation string) *catalogLiveSession {
	t.Helper()
	node.daemon.catalogLiveMu.Lock()
	defer node.daemon.catalogLiveMu.Unlock()
	live := node.daemon.catalogLive[conversation]
	if live == nil {
		t.Fatalf("no discovery pass left %s an entry for status refreshes", conversation)
	}
	return live
}

// publishStopped publishes the session as its status refresh does once the
// move has stopped its process. A discovery pass that misses the stopped
// process drops the entry, so the refresh publishes from live, as one that
// read the status files before that pass does.
func publishStopped(node *moveNode, conversation string, live *catalogLiveSession) {
	node.daemon.catalogLiveMu.Lock()
	node.daemon.catalogLive[conversation] = live
	node.daemon.catalogLiveMu.Unlock()
	node.daemon.publishLive(context.Background(), conversation, registry.SessionActivityFields, func(session *surface.Session) {
		session.Status = surface.StatusOffline
	})
}

// publishedStopped reports whether node wrote the session's row with its
// process stopped, whatever its stream then made of the write.
func publishedStopped(t *testing.T, node *moveNode, conversation string) bool {
	t.Helper()
	window, err := node.reg.CatalogEventsAfter(0, 10000)
	if err != nil {
		t.Fatal(err)
	}
	for _, event := range window.Events {
		var data streamedSession
		if event.Type == "session.upserted" && event.EntityID == conversation && json.Unmarshal(event.Payload, &data) == nil && data.Session != nil && data.Session.Status == "offline" {
			return true
		}
	}
	return false
}

func TestEveryHostKeepsAMovingSessionListedOnItsCatalogStream(t *testing.T) {
	prepare, transfer := &heldStep{}, &heldStep{}
	a, b, c := moveMesh(t, map[string]func(http.Handler) http.Handler{"b": holdSteps(map[string]*heldStep{"prepare": prepare, "transfer": transfer})})
	releaseSteps(t, prepare, transfer)
	session := startMovable(t, a)
	aID, bID := mustHostID(t, a.federationNode), mustHostID(t, b.federationNode)
	passes(a, b, c)
	testkit.Eventually(t, "c to list the session as a's", 15*time.Second, func() bool { return listedOn(t, c, aID, session.ID) })
	streams := map[string]*catalogRecording{"a": recordCatalogStream(t, a), "b": recordCatalogStream(t, b), "c": recordCatalogStream(t, c)}
	refresh := statusRefresh(t, a, session.ID)

	done := make(chan error, 1)
	go func() {
		_, err := a.daemon.moveSession(context.Background(), sessionMoveRequest{SessionID: session.ID, Host: "b"})
		done <- err
	}()
	reachStep(t, prepare, "prepare")
	publishStopped(a, session.ID, refresh)
	passes(a, b, c)
	if !publishedStopped(t, a, session.ID) {
		t.Fatal("a never published the session with its process stopped for the move")
	}
	prepare.release()
	reachStep(t, transfer, "transfer")
	passes(a, b, c)
	if !inSnapshot(t, a, session.ID) {
		t.Fatal("a's snapshot dropped the session while it moved")
	}
	transfer.release()
	if err := <-done; err != nil {
		t.Fatal(err)
	}
	if !listsConversation(t, b, session.ID) {
		t.Fatal("b's snapshot lost the session between taking the move and listing it as its own")
	}
	testkit.Eventually(t, "c to hear the move from a", 15*time.Second, func() bool {
		owner, _ := c.reg.SessionHost(session.ID)
		return owner == bID
	})
	if !listsConversation(t, c, session.ID) {
		t.Fatal("c's snapshot lost the session between a handing it over and b listing it")
	}
	cToB, found := c.daemon.pairedHost("b")
	if !found {
		t.Fatal("c has no host b")
	}
	if _, err := c.daemon.reconcileHost(context.Background(), cToB); err != nil {
		t.Fatal(err)
	}
	if !listsConversation(t, c, session.ID) {
		t.Fatal("c's reconcile with b dropped the session b lists under a's row")
	}
	b.daemon.publishCatalogPresence()
	if !listsConversation(t, b, session.ID) {
		t.Fatal("b's presence pass dropped the session it took before listing it as its own")
	}
	testkit.Eventually(t, "a and c to list the session as b's", 15*time.Second, func() bool {
		passes(a, b, c)
		return listedOn(t, a, bID, session.ID) && listedOn(t, c, bID, session.ID) && listedOn(t, b, "", session.ID)
	})
	for host, stream := range streams {
		keptListed(t, host, stream, session.ID)
	}
}

func TestAMoveTheTargetRefusesKeepsTheSessionListedWhileItStartsAgain(t *testing.T) {
	for _, refused := range []string{"prepare", "transfer"} {
		t.Run(refused, func(t *testing.T) {
			steps := map[string]*heldStep{"prepare": {}, "transfer": {}}
			steps[refused].refuse = true
			a, b, c := moveMesh(t, map[string]func(http.Handler) http.Handler{"b": holdSteps(steps)})
			releaseSteps(t, steps["prepare"], steps["transfer"])
			session := startMovable(t, a)
			aID := mustHostID(t, a.federationNode)
			passes(a, b, c)
			testkit.Eventually(t, "c to list the session as a's", 15*time.Second, func() bool { return listedOn(t, c, aID, session.ID) })
			streams := map[string]*catalogRecording{"a": recordCatalogStream(t, a), "c": recordCatalogStream(t, c)}
			refresh := statusRefresh(t, a, session.ID)

			done := make(chan error, 1)
			go func() {
				_, err := a.daemon.moveSession(context.Background(), sessionMoveRequest{SessionID: session.ID, Host: "b"})
				done <- err
			}()
			reachStep(t, steps["prepare"], "prepare")
			publishStopped(a, session.ID, refresh)
			passes(a, b, c)
			if !publishedStopped(t, a, session.ID) {
				t.Fatal("a never published the session with its process stopped for the move")
			}
			steps["prepare"].release()
			if refused == "transfer" {
				reachStep(t, steps["transfer"], "transfer")
				passes(a, b, c)
				steps["transfer"].release()
			}
			if err := <-done; err == nil || !strings.Contains(err.Error(), "the files did not arrive whole") {
				t.Fatalf("err=%v", err)
			}
			// The move has failed and the session runs again, but no pass
			// has seen it running yet.
			a.daemon.publishCatalogPresence()
			if !inSnapshot(t, a, session.ID) {
				t.Fatal("a's snapshot dropped the session between the failed move and the next pass")
			}
			testkit.Eventually(t, "every host to list the session running on a", 15*time.Second, func() bool {
				passes(a, b, c)
				return listedOn(t, a, "", session.ID) && listedOn(t, c, aID, session.ID)
			})
			for host, stream := range streams {
				keptListed(t, host, stream, session.ID)
			}
		})
	}
}

type heldRootMove struct {
	*claudesurface.Claude
	step *heldStep
}

func (h heldRootMove) MoveToRoot(ctx context.Context, out *surface.MoveOut, moveID, root string) (*surface.Session, error) {
	h.step.arrived.Add(1)
	<-h.step.let
	return h.Claude.MoveToRoot(ctx, out, moveID, root)
}

func TestAMoveToAnotherAccountKeepsTheSessionListedUntilItRunsThere(t *testing.T) {
	step := &heldStep{let: make(chan struct{})}
	node, _, _ := rootMoveNodeThrough(t, func(claude *claudesurface.Claude) surface.Surface { return heldRootMove{Claude: claude, step: step} })
	releaseSteps(t, step)
	session := startMovable(t, node)
	passes(node)
	stream := recordCatalogStream(t, node)
	refresh := statusRefresh(t, node, session.ID)

	done := make(chan error, 1)
	go func() {
		_, err := node.daemon.moveSessionToRoot(context.Background(), sessionMoveRequest{SessionID: session.ID, Root: "work"})
		done <- err
	}()
	reachStep(t, step, "move to the other account")
	publishStopped(node, session.ID, refresh)
	passes(node)
	if !publishedStopped(t, node, session.ID) {
		t.Fatal("the host never published the session with its process stopped for the move")
	}
	step.release()
	if err := <-done; err != nil {
		t.Fatal(err)
	}
	node.daemon.publishCatalogPresence()
	if !inSnapshot(t, node, session.ID) {
		t.Fatal("the snapshot dropped the session before a pass saw it under the other account")
	}
	testkit.Eventually(t, "the session to be listed running under the other account", 15*time.Second, func() bool {
		passes(node)
		return listedOn(t, node, "", session.ID)
	})
	keptListed(t, "the host", stream, session.ID)
}

func TestAPlaceholderLeavesOnceTheTargetsDiscoveryDropsTheSession(t *testing.T) {
	a, b, c := moveMesh(t, nil)
	a.daemon.movedRowPatience = 50 * time.Millisecond
	session := startMovable(t, a)
	bID := mustHostID(t, b.federationNode)
	passes(a, b, c)
	if _, err := a.daemon.moveSession(context.Background(), sessionMoveRequest{SessionID: session.ID, Host: "b"}); err != nil {
		t.Fatal(err)
	}
	time.Sleep(200 * time.Millisecond)
	if !listsConversation(t, a, session.ID) {
		t.Fatal("a dropped the placeholder while b still listed the session it took")
	}
	for range catalogOmissionThreshold {
		if _, err := b.reg.RecordCatalogDiscovery(surface.KindClaude, map[string]struct{}{}, time.Now(), true, catalogOmissionThreshold); err != nil {
			t.Fatal(err)
		}
	}
	testkit.Eventually(t, "a to drop the placeholder b never replaced", 15*time.Second, func() bool { return !listsConversation(t, a, session.ID) })
	testkit.Eventually(t, "a to list the session as b's once b lists it", 15*time.Second, func() bool {
		passes(b)
		return listedOn(t, a, bID, session.ID)
	})
}

func TestAPlaceholderTheTargetReplacesIsNeverDroppedOnTheWay(t *testing.T) {
	a, b, c := moveMesh(t, nil)
	a.daemon.movedRowPatience = 50 * time.Millisecond
	session := startMovable(t, a)
	bID := mustHostID(t, b.federationNode)
	passes(a, b, c)
	stream := recordCatalogStream(t, a)
	if _, err := a.daemon.moveSession(context.Background(), sessionMoveRequest{SessionID: session.ID, Host: "b"}); err != nil {
		t.Fatal(err)
	}
	passes(b)
	testkit.Eventually(t, "a to list the session as b's", 15*time.Second, func() bool { return listedOn(t, a, bID, session.ID) })
	time.Sleep(200 * time.Millisecond)
	if !listedOn(t, a, bID, session.ID) {
		t.Fatal("a dropped the session b lists")
	}
	keptListed(t, "a", stream, session.ID)
}

func TestAPlaceholderStaysWhileTheTargetDoesNotSayWhetherItListsTheSession(t *testing.T) {
	unsaid := func(next http.Handler) http.Handler {
		return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			if r.Method == http.MethodGet && r.URL.Path == "/api/v1/session-move" {
				w.Header().Set(hosts.ResponseHeader, "1")
				writeDashboardJSON(w, http.StatusOK, map[string]string{"state": registry.MoveResumed})
				return
			}
			next.ServeHTTP(w, r)
		})
	}
	a, b, c := moveMesh(t, map[string]func(http.Handler) http.Handler{"b": unsaid})
	a.daemon.movedRowPatience = 50 * time.Millisecond
	session := startMovable(t, a)
	passes(a, b, c)
	if _, err := a.daemon.moveSession(context.Background(), sessionMoveRequest{SessionID: session.ID, Host: "b"}); err != nil {
		t.Fatal(err)
	}
	for range catalogOmissionThreshold {
		if _, err := b.reg.RecordCatalogDiscovery(surface.KindClaude, map[string]struct{}{}, time.Now(), true, catalogOmissionThreshold); err != nil {
			t.Fatal(err)
		}
	}
	time.Sleep(300 * time.Millisecond)
	if !listsConversation(t, a, session.ID) {
		t.Fatal("a dropped the placeholder on an answer that did not say whether b lists the session")
	}
}

func TestEveryMoveOfASessionBackAndForthReachesAThirdComputer(t *testing.T) {
	a, b, c := moveMesh(t, nil)
	if _, err := a.reg.AddProject(registry.ProjectRecord{ID: "project-widget", WorkspaceRoot: a.host.Cwd, Title: "widget", Added: true}, ""); err != nil {
		t.Fatal(err)
	}
	session := startMovable(t, a)
	ids := map[*moveNode]string{a: mustHostID(t, a.federationNode), b: mustHostID(t, b.federationNode)}
	names := map[*moveNode]string{a: "a", b: "b"}
	passes(a, b, c)
	testkit.Eventually(t, "c to list the session as a's", 15*time.Second, func() bool { return listedOn(t, c, ids[a], session.ID) })
	stream := recordCatalogStream(t, c)
	from, to := a, b
	var want []string
	for move := 1; move <= 3; move++ {
		if _, err := from.daemon.moveSession(context.Background(), sessionMoveRequest{SessionID: session.ID, Host: names[to]}); err != nil {
			t.Fatalf("move %d: %v", move, err)
		}
		if !listsConversation(t, to, session.ID) {
			t.Fatalf("move %d: the computer it moved to lost the session before listing it as its own", move)
		}
		testkit.Eventually(t, "c to hear of the move", 15*time.Second, func() bool {
			owner, _ := c.reg.SessionHost(session.ID)
			return owner == ids[to]
		})
		if !listsConversation(t, c, session.ID) {
			t.Fatalf("move %d: c lost the session before the computer it moved to listed it", move)
		}
		testkit.Eventually(t, "c to list the session as its new computer's", 15*time.Second, func() bool {
			passes(to)
			return listedOn(t, c, ids[to], session.ID)
		})
		want = append(want, ids[from]+"::"+session.ID+" -> "+ids[to]+"::"+session.ID)
		from, to = to, from
	}
	var got []string
	for _, event := range stream.conversationEvents(t, session.ID) {
		if event.Session == nil {
			got = append(got, event.SessionID+" -> "+event.RekeyedTo)
		}
	}
	if !slices.Equal(got, want) {
		t.Fatalf("c's stream removed %q, want one removal naming its replacement per move: %q", got, want)
	}
	keptListed(t, "c", stream, session.ID)
}
