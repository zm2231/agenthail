package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"sync"
	"time"

	"github.com/modelcontextprotocol/go-sdk/mcp"
	"github.com/zm2231/agenthail/internal/filewake"
	"github.com/zm2231/agenthail/internal/registry"
)

const (
	remoteInboxSweep = 5 * time.Second
	remoteRetireWait = 2 * time.Second
	remoteNoticeWait = 10 * time.Second
	remoteRetryMost  = 10 * time.Minute
)

type remotePushSession struct {
	identity string
	name     string
	epoch    int64
	notified int64
	// retells counts subscribes and level changes, so a pass collected before one cannot mark it told.
	retells uint64
	// logs: the client asked for log messages with logging/setLevel, so it also gets the notice as one.
	logs bool
	// subscribed: the client subscribed to its inbox; a session that neither subscribed nor asked for logs has nothing to be told by.
	subscribed bool
	// confirming holds one notice confirmation per session, so a client slow to answer is not pinged again meanwhile.
	confirming bool
	// A client with no event stream never answers, so each unanswered notice doubles the wait before the next.
	unanswered int
	retryAt    time.Time
	// Requests run under ctx, so retiring a session ends its waits and Close is not held by them.
	ctx    context.Context
	cancel context.CancelFunc
	// retiring sessions stay tracked until the SDK ends them, so they are neither bound again nor told.
	retiring bool
}

func remoteInboxURI(name string) string { return remoteInboxURIStart + name }

var errRemoteStale = errors.New("the remote credentials changed since this request was verified; reconnect")

// The SDK's InitializedHandler gets no TokenInfo, so a session binds on its first verified message once initialized.
func (m *remoteMCP) track(next mcp.MethodHandler) mcp.MethodHandler {
	return func(ctx context.Context, method string, req mcp.Request) (mcp.Result, error) {
		session, ok := req.GetSession().(*mcp.ServerSession)
		name, info := remoteName(req.GetExtra())
		if !ok || name == "" || session.InitializeParams() == nil {
			return next(ctx, method, req)
		}
		epoch, _ := info.Extra[tokenInfoEpoch].(int64)
		state, err := m.bind(session, info.UserID, name, epoch)
		if errors.Is(err, errRemoteStale) {
			go session.Close()
		}
		if err != nil {
			return nil, err
		}
		requestCtx, cancel := context.WithCancel(ctx)
		defer cancel()
		defer context.AfterFunc(state.ctx, cancel)()
		result, err := next(requestCtx, method, req)
		if params, ok := req.GetParams().(*mcp.UnsubscribeParams); err == nil && ok && params.URI == remoteInboxURI(name) {
			m.mu.Lock()
			state.subscribed = false
			m.mu.Unlock()
		}
		if err == nil && (method == "resources/subscribe" || method == "logging/setLevel") {
			m.mu.Lock()
			if !state.retiring {
				state.notified = 0
				state.retells++
				state.logs = state.logs || method == "logging/setLevel"
				state.subscribed = state.subscribed || method == "resources/subscribe"
				state.unanswered, state.retryAt = 0, time.Time{}
			}
			m.mu.Unlock()
			m.poke()
		}
		return result, err
	}
}

// One lock over the epoch read and the insert: a notice pass either sees the session or read its epoch first.
func (m *remoteMCP) bind(session *mcp.ServerSession, identity, name string, epoch int64) (*remotePushSession, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.stopped.Load() {
		return nil, errRemoteStale
	}
	if state, ok := m.sessions[session]; ok {
		if state.retiring {
			return nil, errRemoteStale
		}
		return state, nil
	}
	current, err := m.d.Registry.RemoteEpoch()
	if err != nil {
		return nil, err
	}
	if epoch < current {
		return nil, errRemoteStale
	}
	ctx, cancel := context.WithCancel(context.Background())
	state := &remotePushSession{identity: identity, name: name, epoch: epoch, ctx: ctx, cancel: cancel}
	m.sessions[session] = state
	go m.unbindWhenDone(session, state)
	m.poke()
	return state, nil
}

func (m *remoteMCP) unbindWhenDone(session *mcp.ServerSession, state *remotePushSession) {
	_ = session.Wait()
	state.cancel()
	m.mu.Lock()
	if m.sessions[session] == state {
		delete(m.sessions, session)
	}
	m.mu.Unlock()
}

// retireLocked starts retiring a bound session; m.mu must be held.
func (m *remoteMCP) retireLocked(session *mcp.ServerSession, state *remotePushSession) {
	if state.retiring {
		return
	}
	state.retiring = true
	state.cancel()
	go session.Close()
}

func retire(sessions map[*mcp.ServerSession]*remotePushSession) {
	var wg sync.WaitGroup
	for session, state := range sessions {
		if state != nil {
			state.cancel()
		}
		wg.Add(1)
		go func() {
			defer wg.Done()
			_ = session.Close()
		}()
	}
	closed := make(chan struct{})
	go func() { wg.Wait(); close(closed) }()
	select {
	case <-closed:
	case <-time.After(remoteRetireWait):
	}
}

// The inbox is served by a template, which a client cannot subscribe to, so each identity's list names its own inbox.
func (m *remoteMCP) listOwnInbox(next mcp.MethodHandler) mcp.MethodHandler {
	return func(ctx context.Context, method string, req mcp.Request) (mcp.Result, error) {
		result, err := next(ctx, method, req)
		list, ok := result.(*mcp.ListResourcesResult)
		name, _ := remoteName(req.GetExtra())
		if err != nil || !ok || method != "resources/list" || name == "" || list.NextCursor != "" {
			return result, err
		}
		list.Resources = append(list.Resources, &mcp.Resource{URI: remoteInboxURI(name), Name: "inbox", Title: "Inbox", Description: "How many messages wait unread in your inbox. Subscribe to be told when one arrives; read them with agenthail_read.", MIMEType: "application/json"})
		list.CacheScope = "private"
		return list, nil
	}
}

func (m *remoteMCP) subscribe(_ context.Context, req *mcp.SubscribeRequest) error {
	name, _ := remoteName(req.Extra)
	if name == "" || req.Params == nil {
		return errors.New("only a remote identity subscribes to an inbox")
	}
	if req.Params.URI != remoteInboxURI(name) {
		return fmt.Errorf("you may subscribe only to your own inbox, %s", remoteInboxURI(name))
	}
	return nil
}

func (m *remoteMCP) readInbox(_ context.Context, req *mcp.ReadResourceRequest) (*mcp.ReadResourceResult, error) {
	name, _ := remoteName(req.Extra)
	if name == "" || req.Params.URI != remoteInboxURI(name) {
		return nil, mcp.ResourceNotFoundError(req.Params.URI)
	}
	unread, err := m.d.Registry.UnreadInbox(name)
	if err != nil {
		return nil, err
	}
	body, err := json.Marshal(remoteNotice(name, unread))
	if err != nil {
		return nil, err
	}
	return &mcp.ReadResourceResult{Cacheable: mcp.Cacheable{CacheScope: "private"}, Contents: []*mcp.ResourceContents{{URI: req.Params.URI, MIMEType: "application/json", Text: string(body)}}}, nil
}

// Contentless, so a notice racing a revocation reveals only that mail is waiting.
func remoteNotice(name string, unread int) map[string]any {
	return map[string]any{"inbox": remoteInboxURI(name), "unread": unread, "next": "Call agenthail_read with no sessionId to read them."}
}

func (m *remoteMCP) poke() {
	select {
	case m.wake <- struct{}{}:
	default:
	}
}

func (d *Daemon) runRemoteInboxNotices(ctx context.Context) {
	m := d.remoteMCP()
	var follow <-chan struct{}
	if path, err := d.Registry.ChangeSignal(registry.ChangeAgentInbox); err != nil {
		d.log.Printf("follow agent inboxes, noticing them every %s instead: %s", remoteInboxSweep, err)
	} else {
		wake := filewake.Follow(path)
		defer wake.Release()
		follow = wake.C()
	}
	ticker := time.NewTicker(remoteInboxSweep)
	defer ticker.Stop()
	for {
		m.notify(ctx)
		select {
		case <-ctx.Done():
			m.closeAll()
			m.notices.Wait()
			return
		case <-ticker.C:
		case <-m.wake:
		case <-follow:
		}
	}
}

func (m *remoteMCP) closeAll() {
	m.admitMu.Lock()
	m.stopped.Store(true)
	m.admitMu.Unlock()
	m.stopRequests()
	drained := make(chan struct{})
	go func() { m.admitted.Wait(); close(drained) }()
	select {
	case <-drained:
		m.retireAll()
	case <-time.After(remoteRetireWait):
		m.retireAll()
		// A request still admitted may yet open a session; retire again once it has gone.
		go func() {
			<-drained
			m.retireAll()
		}()
	}
}

func (m *remoteMCP) retireAll() {
	m.mu.Lock()
	all := map[*mcp.ServerSession]*remotePushSession{}
	for session, state := range m.sessions {
		all[session] = state
	}
	m.mu.Unlock()
	for session := range m.server.Sessions() {
		if _, bound := all[session]; !bound {
			all[session] = nil
		}
	}
	retire(all)
}

func (m *remoteMCP) notify(ctx context.Context) {
	m.mu.Lock()
	idle := len(m.sessions) == 0
	m.mu.Unlock()
	if idle {
		return
	}
	epoch, err := m.d.Registry.RemoteEpoch()
	if err != nil {
		m.d.logRuntimeError("remote inbox notices", err)
		return
	}
	latest, err := m.d.Registry.LatestUnreadInbox()
	if err != nil {
		m.d.logRuntimeError("remote inbox notices", err)
		return
	}
	type due struct {
		session *mcp.ServerSession
		state   *remotePushSession
		name    string
		newest  int64
		retells uint64
		logs    bool
	}
	var notices []due
	now := time.Now()
	m.mu.Lock()
	for session, state := range m.sessions {
		switch newest := latest[state.identity]; {
		case state.retiring:
		case state.epoch < epoch:
			m.retireLocked(session, state)
		case (state.subscribed || state.logs) && newest > state.notified && !state.confirming && !now.Before(state.retryAt) && !m.broadcasting[state.name]:
			state.confirming = true
			notices = append(notices, due{session: session, state: state, name: state.name, newest: newest, retells: state.retells, logs: state.logs})
		}
	}
	for _, notice := range notices {
		m.broadcasting[notice.name] = true
	}
	m.mu.Unlock()
	if len(notices) == 0 {
		return
	}
	release := func() {
		m.mu.Lock()
		for _, notice := range notices {
			delete(m.broadcasting, notice.name)
			notice.state.confirming = false
		}
		m.mu.Unlock()
	}
	if now, err := m.d.Registry.RemoteEpoch(); err != nil || now != epoch {
		release()
		m.poke()
		return
	}
	if m.beforeNotice != nil {
		m.beforeNotice()
	}
	byName := map[string][]due{}
	var names []string
	for _, notice := range notices {
		if _, seen := byName[notice.name]; !seen {
			names = append(names, notice.name)
		}
		byName[notice.name] = append(byName[notice.name], notice)
	}
	unread := map[string]int{}
	for _, name := range names {
		count, err := m.d.Registry.UnreadInbox(name)
		if err != nil {
			m.d.logRuntimeError("remote inbox notices", err)
			release()
			return
		}
		unread[name] = count
	}
	// The SDK writes resources/updated to every subscriber in turn, so one client that stops reading holds back only its own inbox's notices.
	for _, name := range names {
		sent := make(chan struct{})
		// The SDK sends resources/updated on its own background context, so a client that stops reading can hold this past stop; it touches only the notifier's memory, and closeAll ends the sessions it writes to.
		go func() {
			if err := m.server.ResourceUpdated(ctx, &mcp.ResourceUpdatedNotificationParams{URI: remoteInboxURI(name)}); err != nil {
				m.d.logRuntimeError("remote inbox resource updated", err)
			}
			close(sent)
			m.mu.Lock()
			delete(m.broadcasting, name)
			m.mu.Unlock()
			m.poke()
		}()
		for _, notice := range byName[name] {
			m.notices.Go(func() {
				m.settle(ctx, sent, notice.session, notice.state, notice.logs, remoteNotice(name, unread[name]), notice.newest, notice.retells)
			})
		}
	}
}

// The session may already be unbound; settle still clears the confirmation it set.
func (m *remoteMCP) settle(ctx context.Context, sent <-chan struct{}, session *mcp.ServerSession, state *remotePushSession, logs bool, notice map[string]any, newest int64, retells uint64) {
	told := m.confirm(ctx, sent, session, state.ctx, logs, notice)
	m.mu.Lock()
	state.confirming = false
	switch {
	case !told && state.retells == retells:
		state.unanswered++
		state.retryAt = time.Now().Add(remoteRetryAfter(state.unanswered))
	case told && !state.retiring && state.retells == retells && newest > state.notified:
		state.notified = newest
		state.unanswered, state.retryAt = 0, time.Time{}
	}
	m.mu.Unlock()
	if told {
		m.poke()
	}
}

func remoteRetryAfter(unanswered int) time.Duration {
	wait := remoteInboxSweep
	for range unanswered - 1 {
		if wait >= remoteRetryMost {
			break
		}
		wait *= 2
	}
	return min(wait, remoteRetryMost)
}

// The SDK hides per-subscriber resources/updated errors; a ping answered after it on the same stream stands in.
// A broadcast held up by another subscriber that stops reading counts as unanswered once the wait runs out.
func (m *remoteMCP) confirm(ctx context.Context, sent <-chan struct{}, session *mcp.ServerSession, sessionCtx context.Context, logs bool, notice map[string]any) bool {
	ctx, cancel := context.WithTimeout(ctx, remoteNoticeWait)
	defer cancel()
	defer context.AfterFunc(sessionCtx, cancel)()
	select {
	case <-sent:
	case <-ctx.Done():
		return false
	}
	if logs {
		//lint:ignore SA1019 a client that asked for log messages with logging/setLevel keeps getting the notice as one.
		if err := session.Log(ctx, &mcp.LoggingMessageParams{Level: "notice", Logger: "agenthail", Data: notice}); err != nil {
			return false
		}
	}
	return session.Ping(ctx, nil) == nil
}
