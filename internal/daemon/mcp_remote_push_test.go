package daemon

import (
	"context"
	"encoding/json"
	"net/http"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/modelcontextprotocol/go-sdk/mcp"
	"github.com/zm2231/agenthail/internal/cfaccess"
	"github.com/zm2231/agenthail/internal/cfaccess/cfaccesstest"
)

type pushListener struct {
	session *mcp.ClientSession
	updated chan string
	logged  chan map[string]any
}

func (f *remoteFixture) listen(t *testing.T, headers map[string]string) *pushListener {
	t.Helper()
	l := f.subscriber(t, headers)
	//lint:ignore SA1019 a client that sets a level is still sent the notice as a log message.
	if err := l.session.SetLoggingLevel(t.Context(), &mcp.SetLoggingLevelParams{Level: "notice"}); err != nil {
		t.Fatal(err)
	}
	return l
}

func (f *remoteFixture) subscriber(t *testing.T, headers map[string]string) *pushListener {
	t.Helper()
	l := &pushListener{updated: make(chan string, 16), logged: make(chan map[string]any, 16)}
	l.session = f.connect(t, headers, &mcp.ClientOptions{
		ResourceUpdatedHandler: func(_ context.Context, req *mcp.ResourceUpdatedNotificationRequest) { l.updated <- req.Params.URI },
		//lint:ignore SA1019 the listener records any log message, to check who is sent one.
		LoggingMessageHandler: func(_ context.Context, req *mcp.LoggingMessageRequest) {
			encoded, _ := json.Marshal(req.Params.Data)
			var data map[string]any
			_ = json.Unmarshal(encoded, &data)
			l.logged <- data
		},
	})
	if err := l.session.Subscribe(t.Context(), &mcp.SubscribeParams{URI: "agenthail://inbox/scout"}); err != nil {
		t.Fatal(err)
	}
	return l
}

func (l *pushListener) expect(t *testing.T, what string, unread float64, secret string) {
	t.Helper()
	select {
	case uri := <-l.updated:
		if uri != "agenthail://inbox/scout" {
			t.Fatalf("%s: updated %s", what, uri)
		}
	case <-time.After(10 * time.Second):
		t.Fatalf("%s: no resources/updated", what)
	}
	select {
	case data := <-l.logged:
		encoded, _ := json.Marshal(data)
		if data["unread"] != unread || data["inbox"] != "agenthail://inbox/scout" || strings.Contains(string(encoded), secret) || strings.Contains(string(encoded), "builder") {
			t.Fatalf("%s: notice %s", what, encoded)
		}
	case <-time.After(10 * time.Second):
		t.Fatalf("%s: no notice", what)
	}
}

func (f *remoteFixture) notices(t *testing.T) {
	t.Helper()
	ctx, cancel := context.WithCancel(t.Context())
	done := make(chan struct{})
	go func() { f.d.runRemoteInboxNotices(ctx); close(done) }()
	t.Cleanup(func() { cancel(); <-done })
}

func (f *remoteFixture) tracked() int {
	m := f.d.remoteMCP()
	m.mu.Lock()
	defer m.mu.Unlock()
	return len(m.sessions)
}

func TestARemoteIdentityIsPushedAContentlessNoticeAndToldAgainOnReconnect(t *testing.T) {
	for _, mode := range []string{"token only", "access and token"} {
		t.Run(mode, func(t *testing.T) {
			f := newRemoteFixture(t, "client-a")
			headers := map[string]string{"Authorization": "Bearer " + f.token}
			if mode == "access and token" {
				f.access(t)
				headers[cfaccess.Header] = f.issuer.Sign(t, cfaccesstest.Token("client-a"))
			}
			f.notices(t)
			listener := f.listen(t, headers)
			f.deliver(t, "first secret")
			listener.expect(t, "a new message", 1, "secret")
			read, refused := callMCP(t, listener.session, "agenthail_read", nil)
			if messages, _ := read["messages"].([]any); refused || len(messages) != 1 {
				t.Fatalf("read=%v refused=%v", read, refused)
			}
			listener.session.Close()

			f.deliver(t, "second secret")
			listener = f.listen(t, headers)
			listener.expect(t, "unread on reconnect", 2, "secret")
		})
	}
}

func TestACredentialChangeClosesEveryRemoteStreamBeforeAnotherNotice(t *testing.T) {
	changes := map[string]func(*remoteFixture) error{
		"rotate":          func(f *remoteFixture) error { _, _, err := f.r.RotateRemoteIdentity("scout"); return err },
		"off":             func(f *remoteFixture) error { return f.r.UnbindRemoteIdentity("scout") },
		"remove identity": func(f *remoteFixture) error { return f.r.RemoveAgentIdentity("scout") },
		"access cleared and restored": func(f *remoteFixture) error {
			if err := f.r.ClearAccessSettings(); err != nil {
				return err
			}
			return f.r.SetAccessSettings(cfaccesstest.Team, cfaccesstest.AUD)
		},
	}
	for name, change := range changes {
		t.Run(name, func(t *testing.T) {
			f := newRemoteFixture(t, "client-a")
			headers := map[string]string{"Authorization": "Bearer " + f.token}
			if name == "access cleared and restored" {
				f.access(t)
				headers[cfaccess.Header] = f.issuer.Sign(t, cfaccesstest.Token("client-a"))
			}
			f.notices(t)
			listener := f.listen(t, headers)
			for deadline := time.Now().Add(5 * time.Second); f.tracked() != 1; time.Sleep(20 * time.Millisecond) {
				if time.Now().After(deadline) {
					t.Fatal("the listener was never bound")
				}
			}
			if err := change(f); err != nil {
				t.Fatal(err)
			}
			if name != "remove identity" {
				f.deliver(t, "after the change")
			}
			ended := make(chan struct{})
			go func() { _ = listener.session.Wait(); close(ended) }()
			select {
			case <-ended:
			case <-time.After(10 * time.Second):
				t.Fatal("the stream stayed open after the credential changed")
			}
			select {
			case uri := <-listener.updated:
				t.Fatalf("a closed stream was told of %s", uri)
			case data := <-listener.logged:
				t.Fatalf("a closed stream got %v", data)
			default:
			}
		})
	}
}

func TestARevocationRacingANoticeLeaksNoContentAndClosesTheStream(t *testing.T) {
	f := newRemoteFixture(t, "")
	m := f.d.remoteMCP()
	var once sync.Once
	m.beforeNotice = func() {
		once.Do(func() {
			if _, _, err := f.r.RotateRemoteIdentity("scout"); err != nil {
				t.Error(err)
			}
		})
	}
	f.notices(t)
	listener := f.listen(t, map[string]string{"Authorization": "Bearer " + f.token})
	f.deliver(t, "the secret text")
	ended := make(chan struct{})
	go func() { _ = listener.session.Wait(); close(ended) }()
	select {
	case <-ended:
	case <-time.After(10 * time.Second):
		t.Fatal("the stream stayed open after the racing rotation")
	}
	for {
		select {
		case data := <-listener.logged:
			if encoded, _ := json.Marshal(data); strings.Contains(string(encoded), "secret") || strings.Contains(string(encoded), "builder") {
				t.Fatalf("the racing notice carried content: %s", encoded)
			}
			continue
		default:
		}
		break
	}
}

func TestASessionStaysBoundUntilItEndsWhateverTheNotifierIsDoing(t *testing.T) {
	f := newRemoteFixture(t, "")
	m := f.d.remoteMCP()
	stop := make(chan struct{})
	passes := make(chan struct{})
	go func() {
		defer close(passes)
		for {
			select {
			case <-stop:
				return
			default:
				m.notify(t.Context())
			}
		}
	}()
	headers := map[string]string{"Authorization": "Bearer " + f.token}
	first := f.listen(t, headers)
	second := f.listen(t, headers)
	time.Sleep(200 * time.Millisecond)
	if got := f.tracked(); got != 2 {
		close(stop)
		<-passes
		t.Fatalf("tracked=%d while the notifier ran", got)
	}
	first.session.Close()
	for deadline := time.Now().Add(5 * time.Second); f.tracked() != 1; time.Sleep(20 * time.Millisecond) {
		if time.Now().After(deadline) {
			close(stop)
			<-passes
			t.Fatalf("tracked=%d after one session ended", f.tracked())
		}
	}
	close(stop)
	<-passes
	f.deliver(t, "still there")
	m.notify(t.Context())
	second.expect(t, "the remaining session", 1, "still there")
}

func TestAnAbandonedRemoteSessionIsReclaimed(t *testing.T) {
	f := newRemoteFixture(t, "", func(d *Daemon) { d.remoteIdle = 300 * time.Millisecond })
	transport := &mcp.StreamableClientTransport{Endpoint: f.server.URL + "/mcp", HTTPClient: &http.Client{Transport: headerTransport{"Authorization": "Bearer " + f.token}}, MaxRetries: -1, DisableStandaloneSSE: true}
	session, err := mcp.NewClient(&mcp.Implementation{Name: "gone", Version: "1"}, nil).Connect(t.Context(), transport, nil)
	if err != nil {
		t.Fatal(err)
	}
	callMCP(t, session, "agenthail_whoami", nil)
	if f.tracked() != 1 {
		t.Fatalf("tracked=%d after a call", f.tracked())
	}
	for deadline := time.Now().Add(10 * time.Second); f.tracked() != 0; time.Sleep(50 * time.Millisecond) {
		if time.Now().After(deadline) {
			t.Fatal("an abandoned session was never reclaimed")
		}
	}
}

func TestTheInboxResourceSaysOnlyHowManyAreUnread(t *testing.T) {
	f := newRemoteFixture(t, "")
	f.deliver(t, "private words")
	session := f.connect(t, map[string]string{"Authorization": "Bearer " + f.token}, nil)
	resource, err := session.ReadResource(t.Context(), &mcp.ReadResourceParams{URI: "agenthail://inbox/scout"})
	if err != nil || len(resource.Contents) != 1 || strings.Contains(resource.Contents[0].Text, "private") || !strings.Contains(resource.Contents[0].Text, `"unread":1`) {
		t.Fatalf("resource=%+v err=%v", resource, err)
	}
	if _, err := f.r.AddAgentIdentity("builder"); err != nil {
		t.Fatal(err)
	}
	if _, err := session.ReadResource(t.Context(), &mcp.ReadResourceParams{URI: "agenthail://inbox/builder"}); err == nil {
		t.Fatal("read another identity's inbox resource")
	}
	if err := session.Subscribe(t.Context(), &mcp.SubscribeParams{URI: "agenthail://inbox/builder"}); err == nil {
		t.Fatal("subscribed to another identity's inbox")
	}
}

func TestASubscribeDuringANoticePassIsToldAgain(t *testing.T) {
	f := newRemoteFixture(t, "")
	m := f.d.remoteMCP()
	listener := f.listen(t, map[string]string{"Authorization": "Bearer " + f.token})
	var once sync.Once
	m.beforeNotice = func() {
		once.Do(func() {
			if err := listener.session.Subscribe(t.Context(), &mcp.SubscribeParams{URI: "agenthail://inbox/scout"}); err != nil {
				t.Error(err)
			}
		})
	}
	f.deliver(t, "waiting")
	f.notices(t)
	listener.expect(t, "the pass the subscribe interrupted", 1, "waiting")
	listener.expect(t, "the retell the subscribe asked for", 1, "waiting")
}

func TestASessionVerifiedBeforeACredentialChangeIsNeverBound(t *testing.T) {
	f := newRemoteFixture(t, "")
	m := f.d.remoteMCP()
	other, err := f.r.AddAgentIdentity("builder")
	if err != nil {
		t.Fatal(err)
	}
	var once sync.Once
	m.afterEpoch = func() {
		for session := range m.server.Sessions() {
			if session.InitializeParams() != nil {
				once.Do(func() {
					if _, _, err := f.r.BindRemoteIdentity(other.Name, "", ""); err != nil {
						t.Error(err)
					}
				})
			}
		}
	}
	transport := &mcp.StreamableClientTransport{Endpoint: f.server.URL + "/mcp", HTTPClient: &http.Client{Transport: headerTransport{"Authorization": "Bearer " + f.token}}, MaxRetries: -1, DisableStandaloneSSE: true}
	session, err := mcp.NewClient(&mcp.Implementation{Name: "late", Version: "1"}, nil).Connect(t.Context(), transport, nil)
	if err == nil {
		defer session.Close()
	}
	for deadline := time.Now().Add(5 * time.Second); ; time.Sleep(20 * time.Millisecond) {
		live := 0
		for range m.server.Sessions() {
			live++
		}
		if live == 0 && f.tracked() == 0 {
			return
		}
		if time.Now().After(deadline) {
			t.Fatalf("live=%d tracked=%d: a session verified before the change stayed open", live, f.tracked())
		}
	}
}

func TestStoppingTheNotifierClosesEveryRemoteSession(t *testing.T) {
	f := newRemoteFixture(t, "")
	m := f.d.remoteMCP()
	if status, _ := postMCP(t, f.server, map[string]string{"Authorization": "Bearer " + f.token}); status != http.StatusOK {
		t.Fatalf("initialize status=%d", status)
	}
	f.listen(t, map[string]string{"Authorization": "Bearer " + f.token})
	ctx, cancel := context.WithCancel(t.Context())
	done := make(chan struct{})
	go func() { f.d.runRemoteInboxNotices(ctx); close(done) }()
	cancel()
	select {
	case <-done:
	case <-time.After(5 * time.Second):
		t.Fatal("the notifier did not stop")
	}
	for range m.server.Sessions() {
		t.Fatal("a remote session outlived the notifier")
	}
}

func (l *pushListener) longWait() chan error {
	done := make(chan error, 1)
	go func() {
		_, err := l.session.CallTool(context.Background(), callParams("agenthail_wait", map[string]any{"tasks": []string{}, "timeoutSec": 600}))
		done <- err
	}()
	return done
}

func TestRevokingASessionWithALongWaitInFlightEndsBoth(t *testing.T) {
	f := newRemoteFixture(t, "")
	f.notices(t)
	listener := f.listen(t, map[string]string{"Authorization": "Bearer " + f.token})
	waiting := listener.longWait()
	time.Sleep(300 * time.Millisecond)
	if _, _, err := f.r.RotateRemoteIdentity("scout"); err != nil {
		t.Fatal(err)
	}
	f.d.remoteMCP().poke()
	ended := make(chan struct{})
	go func() { _ = listener.session.Wait(); close(ended) }()
	for name, done := range map[string]<-chan struct{}{"session": ended} {
		select {
		case <-done:
		case <-time.After(10 * time.Second):
			t.Fatalf("the %s outlived its revocation while a wait was in flight", name)
		}
	}
	select {
	case <-waiting:
	case <-time.After(10 * time.Second):
		t.Fatal("the in-flight wait outlived its session")
	}
}

func TestStoppingWithALongWaitInFlightIsPromptAndRefusesNewSessions(t *testing.T) {
	f := newRemoteFixture(t, "")
	listener := f.listen(t, map[string]string{"Authorization": "Bearer " + f.token})
	ctx, cancel := context.WithCancel(t.Context())
	done := make(chan struct{})
	go func() { f.d.runRemoteInboxNotices(ctx); close(done) }()
	waiting := listener.longWait()
	time.Sleep(300 * time.Millisecond)
	start := time.Now()
	cancel()
	select {
	case <-done:
	case <-time.After(10 * time.Second):
		t.Fatal("the notifier did not stop while a wait was in flight")
	}
	if took := time.Since(start); took > 5*time.Second {
		t.Fatalf("stopping took %s", took)
	}
	select {
	case <-waiting:
	case <-time.After(10 * time.Second):
		t.Fatal("the in-flight wait outlived the stop")
	}
	if status, _ := postMCP(t, f.server, map[string]string{"Authorization": "Bearer " + f.token}); status != http.StatusServiceUnavailable {
		t.Fatalf("a session opened after the stop got status %d", status)
	}
	for range f.d.remoteMCP().server.Sessions() {
		t.Fatal("a remote session outlived the stop")
	}
}

func TestARetiringSessionHoldsBackNoOtherSessionsNotices(t *testing.T) {
	f := newRemoteFixture(t, "")
	m := f.d.remoteMCP()
	headers := map[string]string{"Authorization": "Bearer " + f.token}
	retiring := f.listen(t, headers)
	live := f.listen(t, headers)
	m.mu.Lock()
	var held *remotePushSession
	var notifiedBefore int64
	var retellsBefore uint64
	for session, state := range m.sessions {
		if session.ID() == retiring.session.ID() {
			state.retiring = true
			held, notifiedBefore, retellsBefore = state, state.notified, state.retells
		}
	}
	m.mu.Unlock()
	if held == nil {
		t.Fatal("the first listener was never bound")
	}
	f.deliver(t, "for the live one")
	m.notify(t.Context())
	live.expect(t, "the live session", 1, "for the live one")
	if err := retiring.session.Subscribe(t.Context(), &mcp.SubscribeParams{URI: "agenthail://inbox/scout"}); err == nil {
		t.Fatal("a retiring session was bound again")
	}
	m.mu.Lock()
	notified, retells := held.notified, held.retells
	m.mu.Unlock()
	if notified != notifiedBefore || retells != retellsBefore {
		t.Fatalf("a retiring session was told or retold: notified=%d retells=%d", notified, retells)
	}
}

func (f *remoteFixture) notified(t *testing.T, session string) (notified int64, confirming bool) {
	t.Helper()
	m := f.d.remoteMCP()
	m.mu.Lock()
	defer m.mu.Unlock()
	for bound, state := range m.sessions {
		if bound.ID() == session {
			return state.notified, state.confirming
		}
	}
	t.Fatalf("session %s is not bound", session)
	return 0, false
}

func TestAClientThatNeverAskedForLogsIsToldByTheResourceAlone(t *testing.T) {
	f := newRemoteFixture(t, "")
	f.notices(t)
	listener := f.subscriber(t, map[string]string{"Authorization": "Bearer " + f.token})
	f.deliver(t, "plain")
	select {
	case uri := <-listener.updated:
		if uri != "agenthail://inbox/scout" {
			t.Fatalf("updated %s", uri)
		}
	case <-time.After(10 * time.Second):
		t.Fatal("no resources/updated")
	}
	for deadline := time.Now().Add(10 * time.Second); ; time.Sleep(20 * time.Millisecond) {
		if notified, _ := f.notified(t, listener.session.ID()); notified > 0 {
			break
		}
		if time.Now().After(deadline) {
			t.Fatal("a client that answered after its notice was never counted told")
		}
	}
	select {
	case data := <-listener.logged:
		t.Fatalf("a client that never set a log level was sent %v", data)
	default:
	}
	read, refused := callMCP(t, listener.session, "agenthail_read", nil)
	if messages, _ := read["messages"].([]any); refused || len(messages) != 1 {
		t.Fatalf("read=%v refused=%v", read, refused)
	}
}

func TestAClientWithNoStreamToTellIsNotCountedTold(t *testing.T) {
	f := newRemoteFixture(t, "")
	transport := &mcp.StreamableClientTransport{Endpoint: f.server.URL + "/mcp", HTTPClient: &http.Client{Transport: headerTransport{"Authorization": "Bearer " + f.token}}, MaxRetries: -1, DisableStandaloneSSE: true}
	session, err := mcp.NewClient(&mcp.Implementation{Name: "streamless", Version: "1"}, nil).Connect(t.Context(), transport, nil)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { session.Close() })
	if err := session.Subscribe(t.Context(), &mcp.SubscribeParams{URI: "agenthail://inbox/scout"}); err != nil {
		t.Fatal(err)
	}
	f.deliver(t, "unheard")
	f.d.remoteMCP().notify(t.Context())
	for deadline := time.Now().Add(2 * remoteNoticeWait); ; time.Sleep(20 * time.Millisecond) {
		notified, confirming := f.notified(t, session.ID())
		if notified > 0 {
			t.Fatal("a client with no stream to carry its notice was counted told")
		}
		if !confirming {
			break
		}
		if time.Now().After(deadline) {
			t.Fatal("the notice confirmation never finished")
		}
	}
	f.d.remoteMCP().notify(t.Context())
	if _, confirming := f.notified(t, session.ID()); confirming {
		t.Fatal("a client that never answered was pinged again on the next pass")
	}
}

func TestAnUnansweredNoticeWaitsLongerEachTime(t *testing.T) {
	got := []time.Duration{}
	for unanswered := 1; unanswered <= 9; unanswered++ {
		got = append(got, remoteRetryAfter(unanswered))
	}
	want := []time.Duration{5 * time.Second, 10 * time.Second, 20 * time.Second, 40 * time.Second, 80 * time.Second, 160 * time.Second, 320 * time.Second, 10 * time.Minute, 10 * time.Minute}
	if !slices.Equal(got, want) {
		t.Fatalf("waits %v, want %v", got, want)
	}
}

func TestAClientThatNeitherSubscribesNorAsksForLogsIsNeitherPingedNorCountedTold(t *testing.T) {
	for _, mode := range []string{"never subscribed", "unsubscribed"} {
		t.Run(mode, func(t *testing.T) {
			f := newRemoteFixture(t, "")
			pinged := make(chan struct{}, 4)
			client := mcp.NewClient(&mcp.Implementation{Name: "quiet", Version: "1"}, nil)
			client.AddReceivingMiddleware(func(next mcp.MethodHandler) mcp.MethodHandler {
				return func(ctx context.Context, method string, req mcp.Request) (mcp.Result, error) {
					if method == "ping" {
						pinged <- struct{}{}
					}
					return next(ctx, method, req)
				}
			})
			transport := &mcp.StreamableClientTransport{Endpoint: f.server.URL + "/mcp", HTTPClient: &http.Client{Transport: headerTransport{"Authorization": "Bearer " + f.token}}, MaxRetries: -1}
			session, err := client.Connect(t.Context(), transport, nil)
			if err != nil {
				t.Fatal(err)
			}
			t.Cleanup(func() { session.Close() })
			callMCP(t, session, "agenthail_whoami", nil)
			if mode == "unsubscribed" {
				params := &mcp.SubscribeParams{URI: "agenthail://inbox/scout"}
				if err := session.Subscribe(t.Context(), params); err != nil {
					t.Fatal(err)
				}
				if err := session.Unsubscribe(t.Context(), &mcp.UnsubscribeParams{URI: params.URI}); err != nil {
					t.Fatal(err)
				}
			}
			f.deliver(t, "nowhere to go")
			f.d.remoteMCP().notify(t.Context())
			select {
			case <-pinged:
				t.Fatal("a client with nothing to be told by was pinged")
			case <-time.After(500 * time.Millisecond):
			}
			if notified, confirming := f.notified(t, session.ID()); notified != 0 || confirming {
				t.Fatalf("notified=%d confirming=%v", notified, confirming)
			}
		})
	}
}

func TestUnsubscribingFromAnotherURIKeepsTheInboxNotices(t *testing.T) {
	f := newRemoteFixture(t, "")
	f.notices(t)
	listener := f.subscriber(t, map[string]string{"Authorization": "Bearer " + f.token})
	if err := listener.session.Unsubscribe(t.Context(), &mcp.UnsubscribeParams{URI: "agenthail://inbox/someone-else"}); err != nil {
		t.Fatal(err)
	}
	f.deliver(t, "still subscribed")
	select {
	case <-listener.updated:
	case <-time.After(10 * time.Second):
		t.Fatal("an unrelated unsubscribe stopped the inbox notices")
	}
}

func TestRetiringASessionWhileItsInboxBroadcastIsHeldEndsItsConfirmation(t *testing.T) {
	f := newRemoteFixture(t, "")
	m := f.d.remoteMCP()
	listener := f.subscriber(t, map[string]string{"Authorization": "Bearer " + f.token})
	var session *mcp.ServerSession
	var state *remotePushSession
	m.mu.Lock()
	for bound, s := range m.sessions {
		if bound.ID() == listener.session.ID() {
			session, state = bound, s
			state.confirming = true
		}
	}
	m.mu.Unlock()
	if state == nil {
		t.Fatal("the listener was never bound")
	}
	held := make(chan struct{})
	done := make(chan struct{})
	go func() {
		m.settle(t.Context(), held, session, state, false, remoteNotice("scout", 1), 1, state.retells)
		close(done)
	}()
	m.mu.Lock()
	m.retireLocked(session, state)
	m.mu.Unlock()
	select {
	case <-done:
	case <-time.After(remoteNoticeWait / 2):
		t.Fatal("a held broadcast kept a retired session's confirmation waiting")
	}
	m.mu.Lock()
	confirming, notified := state.confirming, state.notified
	m.mu.Unlock()
	if confirming || notified != 0 {
		t.Fatalf("confirming=%v notified=%d after retirement", confirming, notified)
	}
}

func TestEachIdentityListsOnlyItsOwnInboxToSubscribeTo(t *testing.T) {
	f := newRemoteFixture(t, "")
	if _, err := f.r.AddAgentIdentity("builder"); err != nil {
		t.Fatal(err)
	}
	_, builderToken, err := f.r.BindRemoteIdentity("builder", "", "")
	if err != nil {
		t.Fatal(err)
	}
	for identity, token := range map[string]string{"scout": f.token, "builder": builderToken} {
		session := f.connect(t, map[string]string{"Authorization": "Bearer " + token}, nil)
		listed, err := session.ListResources(t.Context(), nil)
		if err != nil {
			t.Fatal(err)
		}
		var uris []string
		for _, resource := range listed.Resources {
			uris = append(uris, resource.URI)
		}
		if want := []string{"agenthail://inbox/" + identity}; !slices.Equal(uris, want) || listed.CacheScope != "private" {
			t.Fatalf("%s listed %v (cache %q), want %v private", identity, uris, listed.CacheScope, want)
		}
		if err := session.Subscribe(t.Context(), &mcp.SubscribeParams{URI: uris[0]}); err != nil {
			t.Fatalf("%s could not subscribe to the inbox it was listed: %v", identity, err)
		}
		read, err := session.ReadResource(t.Context(), &mcp.ReadResourceParams{URI: uris[0]})
		if err != nil {
			t.Fatal(err)
		}
		if read.CacheScope != "private" {
			t.Fatalf("%s read its own inbox with cache scope %q", identity, read.CacheScope)
		}
	}
}
