// Package codextest serves a fake Codex app-server daemon on the
// $CODEX_HOME control socket for tests. It keeps Codex's thread lifecycle:
// threads it creates or resumes are loaded and accept direct input, a turn
// can only start on a loaded thread, and every thread records its creator in
// originator. A test can answer any method itself with a Responder.
package codextest

import (
	"encoding/json"
	"fmt"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"sort"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/gorilla/websocket"
)

// Responder answers one JSON-RPC request. A nil result leaves the method to
// the fake's lifecycle; a result with an "error" key becomes a JSON-RPC
// error; Drop closes the connection without a response.
type Responder func(method string, params map[string]any) map[string]any

// Drop makes the fake close the connection instead of answering, the way a
// daemon that dies mid-request does.
var Drop = map[string]any{"drop": true}

type Call struct {
	Method string
	Params map[string]any
}

type Turn struct {
	ID          string
	Status      string
	User        string
	Assistant   string
	Model       string
	Effort      string
	Mode        string
	CompletedAt time.Time
}

type Thread struct {
	ID         string
	Cwd        string
	Originator string
	Turns      []Turn
	// ActiveFlags are what an active thread reports it is blocked on, such as
	// waitingOnApproval.
	ActiveFlags []string
	// Source is the thread's app-server source; empty is "vscode".
	Source any
	// Model is the thread's model. thread/resume changes it only for a thread
	// that is not loaded; turn/start with a model changes it for good.
	Model string
	// Effort and Mode are what thread/settings/update last set; they reach
	// every later turn, as Codex keeps them on the thread.
	Effort string
	Mode   string
	// Name is what thread/name/set last gave the thread.
	Name string
}

type Daemon struct {
	Home      string
	mu        sync.Mutex
	respond   Responder
	calls     []Call
	pending   []map[string]any
	threads   map[string]*Thread
	order     []string
	loaded    map[string]bool
	heldBy    map[string]bool
	unwatched map[string]bool
	reloads   int
	hangUp    time.Duration
	loadedCfg map[string]map[string]any
	receipts  map[string]*receipt
	conns     map[*connection]bool
	called    chan struct{}
	next      int
	server    *http.Server
	responses []map[string]any
	open      []map[string]any
}

// connection is one client of the fake. Like the app-server, it receives a
// thread's item, turn and token notifications only once it has started or
// resumed that thread.
type connection struct {
	ws         *websocket.Conn
	writeMu    sync.Mutex
	subscribed map[string]bool
	left       map[string]bool
}

func (c *connection) write(message map[string]any) {
	c.writeMu.Lock()
	defer c.writeMu.Unlock()
	_ = c.ws.WriteJSON(message)
}

// broadcastNotifications reach every connection, subscribed or not, as the
// app-server sends them.
var broadcastNotifications = map[string]bool{"thread/status/changed": true, "thread/goal/cleared": true, "thread/readState/changed": true}

func (c *connection) receives(notification map[string]any) bool {
	method, _ := notification["method"].(string)
	params, _ := notification["params"].(map[string]any)
	threadID, _ := params["threadId"].(string)
	return threadID == "" || broadcastNotifications[method] || c.subscribed[threadID]
}

// takeLocked removes and returns the pending notifications c receives.
func (d *Daemon) takeLocked(c *connection) []map[string]any {
	var taken, kept []map[string]any
	for _, notification := range d.pending {
		if c.receives(notification) {
			taken = append(taken, notification)
		} else {
			kept = append(kept, notification)
		}
	}
	d.pending = kept
	return taken
}

// Home creates an isolated CODEX_HOME and HOME. The control socket path must
// stay short, so it lives under /tmp.
func Home(t testing.TB) string {
	t.Helper()
	home, err := os.MkdirTemp("/tmp", "ah-")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(home) })
	t.Setenv("CODEX_HOME", home)
	t.Setenv("HOME", home)
	return home
}

func SocketPath(home string) string {
	return filepath.Join(home, "app-server-control", "app-server-control.sock")
}

func Start(t testing.TB, respond Responder) *Daemon {
	t.Helper()
	return Serve(t, Home(t), respond)
}

// Serve listens on home's control socket. It is safe to call from a
// goroutine, as a fake `codex app-server daemon start` does.
func Serve(t testing.TB, home string, respond Responder) *Daemon {
	if respond == nil {
		respond = func(string, map[string]any) map[string]any { return nil }
	}
	if err := os.MkdirAll(filepath.Dir(SocketPath(home)), 0700); err != nil {
		t.Error(err)
		return nil
	}
	_ = os.Remove(SocketPath(home))
	listener, err := net.Listen("unix", SocketPath(home))
	if err != nil {
		t.Error(err)
		return nil
	}
	daemon := &Daemon{Home: home, respond: respond, threads: map[string]*Thread{}, loaded: map[string]bool{}, conns: map[*connection]bool{}, called: make(chan struct{})}
	upgrader := websocket.Upgrader{}
	daemon.server = &http.Server{Handler: http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		connection, err := upgrader.Upgrade(w, r, nil)
		if err != nil {
			return
		}
		defer connection.Close()
		daemon.serve(connection)
	})}
	go daemon.server.Serve(listener)
	t.Cleanup(daemon.Stop)
	return daemon
}

// Stop ends the daemon the way a crash does: connections close and every
// loaded thread is unloaded, while the socket file stays behind.
func (d *Daemon) Stop() {
	_ = d.server.Close()
	d.mu.Lock()
	d.loaded = map[string]bool{}
	d.unwatched = nil
	d.mu.Unlock()
}

func (d *Daemon) serve(ws *websocket.Conn) {
	conn := &connection{ws: ws, subscribed: map[string]bool{}}
	d.mu.Lock()
	d.conns[conn] = true
	d.mu.Unlock()
	defer func() {
		d.mu.Lock()
		hangUp := d.hangUp
		d.mu.Unlock()
		time.Sleep(hangUp)
		d.mu.Lock()
		delete(d.conns, conn)
		for threadID := range conn.subscribed {
			d.leaveLocked(threadID)
		}
		d.mu.Unlock()
	}()
	for {
		var request map[string]any
		if ws.ReadJSON(&request) != nil {
			return
		}
		id, hasID := request["id"]
		if !hasID {
			continue
		}
		method, _ := request["method"].(string)
		if method == "" {
			d.mu.Lock()
			d.responses = append(d.responses, request)
			resolved := d.resolveLocked(id)
			d.mu.Unlock()
			if resolved != nil {
				d.Notify("serverRequest/resolved", resolved)
			}
			continue
		}
		params, _ := request["params"].(map[string]any)
		d.mu.Lock()
		d.calls = append(d.calls, Call{Method: method, Params: params})
		close(d.called)
		d.called = make(chan struct{})
		d.mu.Unlock()
		result := d.respond(method, params)
		if result != nil && result["drop"] == true {
			return
		}
		result = d.lifecycle(method, params, result)
		_, failed := result["error"]
		d.mu.Lock()
		if !failed && (method == "thread/start" || method == "thread/resume") {
			threadID, _ := params["threadId"].(string)
			if thread, _ := result["thread"].(map[string]any); threadID == "" && thread != nil {
				threadID, _ = thread["id"].(string)
			}
			if threadID != "" {
				conn.subscribed[threadID] = true
				if conn.left[threadID] {
					delete(conn.left, threadID)
					d.reloads++
				}
			}
		}
		if !failed && method == "thread/unsubscribe" {
			threadID, _ := params["threadId"].(string)
			delete(conn.subscribed, threadID)
			if conn.left == nil {
				conn.left = map[string]bool{}
			}
			conn.left[threadID] = true
			d.leaveLocked(threadID)
		}
		notifications := d.takeLocked(conn)
		d.mu.Unlock()
		for _, notification := range notifications {
			conn.write(notification)
		}
		response := map[string]any{"id": id, "result": result}
		if failed {
			response = map[string]any{"id": id, "error": result["error"]}
		}
		conn.write(response)
		if result["closeAfterReply"] == true {
			return
		}
		if !failed && method == "thread/readState/update" {
			threadID, _ := params["threadId"].(string)
			d.Notify("thread/readState/changed", map[string]any{"threadId": threadID, "readState": result["readState"]})
		}
		if !failed && method == "turn/start" {
			threadID, _ := params["threadId"].(string)
			d.Notify("thread/status/changed", map[string]any{"threadId": threadID, "status": map[string]any{"type": "active", "activeFlags": []any{}}})
		}
		if !failed && method == "thread/resume" {
			threadID, _ := params["threadId"].(string)
			for _, open := range d.openFor(threadID) {
				conn.write(open)
			}
		}
	}
}

// OpenRequest holds a server request open on a thread the way the
// app-server holds an approval or a question: it goes to every connection
// subscribed to the thread now, again to each connection that resumes the
// thread later, and stays open until a client answers it. The thread reports
// the matching waiting flag meanwhile; the first answer resolves it, which
// every subscriber hears as serverRequest/resolved.
func (d *Daemon) OpenRequest(id any, method string, params map[string]any) {
	message := map[string]any{"id": id, "method": method, "params": params}
	threadID, _ := params["threadId"].(string)
	d.mu.Lock()
	d.open = append(d.open, message)
	d.flagLocked(threadID)
	var subscribers []*connection
	for conn := range d.conns {
		if conn.subscribed[threadID] {
			subscribers = append(subscribers, conn)
		}
	}
	d.mu.Unlock()
	for _, conn := range subscribers {
		conn.write(message)
	}
}

// Answer resolves an open request the way another client's answer does.
func (d *Daemon) Answer(id any) {
	d.mu.Lock()
	resolved := d.resolveLocked(id)
	d.mu.Unlock()
	if resolved != nil {
		d.Notify("serverRequest/resolved", resolved)
	}
}

func (d *Daemon) openFor(threadID string) []map[string]any {
	d.mu.Lock()
	defer d.mu.Unlock()
	var open []map[string]any
	for _, message := range d.open {
		if params, _ := message["params"].(map[string]any); params["threadId"] == threadID {
			open = append(open, message)
		}
	}
	return open
}

func (d *Daemon) resolveLocked(id any) map[string]any {
	for index, message := range d.open {
		if fmt.Sprint(message["id"]) != fmt.Sprint(id) {
			continue
		}
		d.open = append(d.open[:index:index], d.open[index+1:]...)
		params, _ := message["params"].(map[string]any)
		threadID, _ := params["threadId"].(string)
		d.flagLocked(threadID)
		return map[string]any{"threadId": threadID, "requestId": message["id"]}
	}
	return nil
}

// Subscribers counts the connections following a thread now.
func (d *Daemon) Subscribers(threadID string) int {
	d.mu.Lock()
	defer d.mu.Unlock()
	count := 0
	for conn := range d.conns {
		if conn.subscribed[threadID] {
			count++
		}
	}
	return count
}

// A loaded thread that no connection follows stays loaded, as in the
// app-server, and the next resume that carries a config rebuilds it with that
// config; one without joins it as loaded.
func (d *Daemon) leaveLocked(threadID string) {
	if d.heldBy[threadID] || !d.loaded[threadID] {
		return
	}
	for conn := range d.conns {
		if conn.subscribed[threadID] {
			return
		}
	}
	if d.unwatched == nil {
		d.unwatched = map[string]bool{}
	}
	d.unwatched[threadID] = true
}

func (d *Daemon) flagLocked(threadID string) {
	thread := d.threads[threadID]
	if thread == nil {
		return
	}
	thread.ActiveFlags = nil
	for _, message := range d.open {
		params, _ := message["params"].(map[string]any)
		if params["threadId"] != threadID {
			continue
		}
		flag := "waitingOnApproval"
		if message["method"] == "item/tool/requestUserInput" {
			flag = "waitingOnUserInput"
		}
		if !slices.Contains(thread.ActiveFlags, flag) {
			thread.ActiveFlags = append(thread.ActiveFlags, flag)
		}
	}
}

func (d *Daemon) Calls(method string) []map[string]any {
	d.mu.Lock()
	defer d.mu.Unlock()
	var params []map[string]any
	for _, call := range d.calls {
		if call.Method == method {
			params = append(params, call.Params)
		}
	}
	return params
}

// CallMade closes when the fake records its next call.
func (d *Daemon) CallMade() <-chan struct{} {
	d.mu.Lock()
	defer d.mu.Unlock()
	return d.called
}

func (d *Daemon) Methods() []string {
	d.mu.Lock()
	defer d.mu.Unlock()
	methods := make([]string, 0, len(d.calls))
	for _, call := range d.calls {
		methods = append(methods, call.Method)
	}
	return methods
}

// Notify sends a notification to every connection that receives it. With
// none connected yet, it waits and goes out ahead of the next response to a
// connection that does.
func (d *Daemon) Notify(method string, params map[string]any) {
	d.deliver(map[string]any{"method": method, "params": params})
}

// Request sends a server request, such as item/tool/call, the way Notify
// sends a notification. The client's answer is in Responses.
func (d *Daemon) Request(id any, method string, params map[string]any) {
	d.deliver(map[string]any{"id": id, "method": method, "params": params})
}

// Responses are the answers clients sent to server requests.
// Connections counts the clients connected now.
func (d *Daemon) Connections() int {
	d.mu.Lock()
	defer d.mu.Unlock()
	return len(d.conns)
}

func (d *Daemon) Responses() []map[string]any {
	d.mu.Lock()
	defer d.mu.Unlock()
	return append([]map[string]any(nil), d.responses...)
}

func (d *Daemon) deliver(message map[string]any) {
	d.mu.Lock()
	d.pending = append(d.pending, message)
	deliveries := map[*connection][]map[string]any{}
	for conn := range d.conns {
		for _, notification := range d.pending {
			if conn.receives(notification) {
				deliveries[conn] = append(deliveries[conn], notification)
			}
		}
	}
	if len(deliveries) > 0 {
		var kept []map[string]any
		for _, notification := range d.pending {
			delivered := false
			for conn := range deliveries {
				delivered = delivered || conn.receives(notification)
			}
			if !delivered {
				kept = append(kept, notification)
			}
		}
		d.pending = kept
	}
	d.mu.Unlock()
	for conn, notifications := range deliveries {
		for _, notification := range notifications {
			conn.write(notification)
		}
	}
}

func (d *Daemon) AddThread(thread Thread) {
	d.mu.Lock()
	defer d.mu.Unlock()
	stored := thread
	d.threads[thread.ID] = &stored
	d.order = append(d.order, thread.ID)
	d.writeRollout(&stored)
}

func (d *Daemon) RolloutPath(threadID string) string {
	d.mu.Lock()
	defer d.mu.Unlock()
	if thread := d.threads[threadID]; thread != nil {
		return d.rolloutPath(thread)
	}
	return ""
}

// rolloutPath is where Codex keeps the thread's rollout, dated by the thread
// id's UUIDv7 timestamp.
func (d *Daemon) rolloutPath(thread *Thread) string {
	digits := strings.ReplaceAll(thread.ID, "-", "")
	if len(digits) < 12 || thread.Originator == "" {
		return ""
	}
	millis, err := strconv.ParseInt(digits[:12], 16, 64)
	if err != nil {
		return ""
	}
	created := time.UnixMilli(millis)
	return filepath.Join(d.Home, "sessions", created.Format("2006"), created.Format("01"), created.Format("02"), "rollout-"+created.Format("2006-01-02T15-04-05")+"-"+thread.ID+".jsonl")
}

func (d *Daemon) writeRollout(thread *Thread) {
	path := d.rolloutPath(thread)
	if path == "" {
		return
	}
	meta, _ := json.Marshal(map[string]any{"type": "session_meta", "payload": map[string]any{"id": thread.ID, "originator": thread.Originator, "source": "vscode", "cwd": thread.Cwd}})
	if os.MkdirAll(filepath.Dir(path), 0700) == nil {
		_ = os.WriteFile(path, append(meta, '\n'), 0600)
	}
}

func (d *Daemon) appendRollout(thread *Thread, record map[string]any) {
	path := d.rolloutPath(thread)
	if path == "" {
		return
	}
	file, err := os.OpenFile(path, os.O_APPEND|os.O_WRONLY, 0600)
	if err != nil {
		return
	}
	defer file.Close()
	line, _ := json.Marshal(record)
	_, _ = file.Write(append(line, '\n'))
}

func collaborationMode(thread *Thread) map[string]any {
	mode := thread.Mode
	if mode == "" {
		mode = "default"
	}
	return map[string]any{"mode": mode, "settings": map[string]any{"model": thread.Model, "reasoning_effort": thread.Effort}}
}

func (d *Daemon) Unload(threadID string) {
	d.mu.Lock()
	defer d.mu.Unlock()
	delete(d.loaded, threadID)
	delete(d.unwatched, threadID)
}

func (d *Daemon) Load(threadID string) {
	d.mu.Lock()
	defer d.mu.Unlock()
	d.loaded[threadID] = true
	delete(d.unwatched, threadID)
}

// Reloads counts the times a connection unsubscribed from a thread and then
// resumed it, the way a client reloads a thread to change its config.
func (d *Daemon) Reloads() int {
	d.mu.Lock()
	defer d.mu.Unlock()
	return d.reloads
}

// SlowHangUp keeps a closed connection subscribed for wait, as a busy
// app-server does until it reads the disconnect.
func (d *Daemon) SlowHangUp(wait time.Duration) {
	d.mu.Lock()
	defer d.mu.Unlock()
	d.hangUp = wait
}

// HoldElsewhere counts a client outside the fake as following the thread, so
// a resume joins it as loaded.
func (d *Daemon) HoldElsewhere(threadID string, held bool) {
	d.mu.Lock()
	defer d.mu.Unlock()
	if d.heldBy == nil {
		d.heldBy = map[string]bool{}
	}
	d.heldBy[threadID] = held
}

func (d *Daemon) LoadedConfig(threadID string) map[string]any {
	d.mu.Lock()
	defer d.mu.Unlock()
	return d.loadedCfg[threadID]
}

func (d *Daemon) SetThreadModel(threadID, model string) {
	d.mu.Lock()
	defer d.mu.Unlock()
	if thread := d.threads[threadID]; thread != nil {
		thread.Model = model
	}
}

func (d *Daemon) Loaded(threadID string) bool {
	d.mu.Lock()
	defer d.mu.Unlock()
	return d.loaded[threadID]
}

func (d *Daemon) CompleteTurn(threadID, reply string) {
	d.mu.Lock()
	var changed map[string]any
	if turn := d.activeTurn(threadID); turn != nil {
		turn.Status = "completed"
		turn.Assistant = reply
		turn.CompletedAt = time.Now()
		changed = d.markTurnUnreadLocked(threadID, turn.ID)
	}
	d.mu.Unlock()
	if changed != nil {
		d.Notify("thread/readState/changed", changed)
	}
}

// SetActiveFlags sets what the thread's active turn reports it is waiting on.
func (d *Daemon) SetActiveFlags(threadID string, flags ...string) {
	d.mu.Lock()
	defer d.mu.Unlock()
	if thread := d.threads[threadID]; thread != nil {
		thread.ActiveFlags = flags
	}
}

func (d *Daemon) Thread(threadID string) (Thread, bool) {
	d.mu.Lock()
	defer d.mu.Unlock()
	thread, ok := d.threads[threadID]
	if !ok {
		return Thread{}, false
	}
	snapshot := *thread
	snapshot.Turns = append([]Turn(nil), thread.Turns...)
	return snapshot, true
}

func (d *Daemon) activeTurn(threadID string) *Turn {
	thread := d.threads[threadID]
	if thread == nil || len(thread.Turns) == 0 {
		return nil
	}
	turn := &thread.Turns[len(thread.Turns)-1]
	if turn.Status != "inProgress" {
		return nil
	}
	return turn
}

func rpcError(message string) map[string]any {
	return map[string]any{"error": map[string]any{"code": -32600, "message": message}}
}

func inputText(params map[string]any) string {
	input, _ := params["input"].([]any)
	for _, raw := range input {
		item, _ := raw.(map[string]any)
		if text, _ := item["text"].(string); text != "" {
			return text
		}
	}
	return ""
}

// lifecycle answers what the test left unanswered and fills in what a real
// daemon always reports about a thread the test described only partly.
func (d *Daemon) lifecycle(method string, params map[string]any, result map[string]any) map[string]any {
	d.mu.Lock()
	defer d.mu.Unlock()
	if _, failed := result["error"]; failed {
		return result
	}
	threadID, _ := params["threadId"].(string)
	if result != nil {
		d.fill(method, threadID, result)
		return result
	}
	switch method {
	case "thread/start":
		d.next++
		id := fmt.Sprintf("019f004a-0000-7000-8000-%012d", d.next)
		cwd, _ := params["cwd"].(string)
		d.threads[id] = &Thread{ID: id, Cwd: cwd, Originator: "agenthail"}
		d.order = append(d.order, id)
		d.writeRollout(d.threads[id])
		d.loaded[id] = true
		return map[string]any{"cwd": cwd, "thread": d.threadJSON(d.threads[id], false)}
	case "thread/fork":
		source := d.threads[threadID]
		if source == nil {
			return rpcError("thread not found: " + threadID)
		}
		d.next++
		id := fmt.Sprintf("019f004a-0000-7000-8000-%012d", d.next)
		d.threads[id] = &Thread{ID: id, Cwd: source.Cwd, Originator: "agenthail", Model: source.Model, Effort: source.Effort, Mode: source.Mode}
		d.order = append(d.order, id)
		d.writeRollout(d.threads[id])
		d.loaded[id] = true
		return map[string]any{"cwd": source.Cwd, "thread": d.threadJSON(d.threads[id], false)}
	case "thread/resume":
		thread := d.threads[threadID]
		if thread == nil {
			return rpcError("thread not found: " + threadID)
		}
		config, overrides := params["config"].(map[string]any)
		fresh := !d.loaded[threadID] || d.unwatched[threadID] && overrides
		delete(d.unwatched, threadID)
		if model, _ := params["model"].(string); model != "" && fresh {
			thread.Model = model
		}
		if fresh {
			if d.loadedCfg == nil {
				d.loadedCfg = map[string]map[string]any{}
			}
			d.loadedCfg[threadID] = config
		}
		d.loaded[threadID] = true
		return map[string]any{"thread": d.threadJSON(thread, false), "model": thread.Model}
	case "thread/unsubscribe":
		return map[string]any{"status": "unsubscribed"}
	case "thread/name/set":
		thread := d.threads[threadID]
		if thread == nil {
			return rpcError("thread not found: " + threadID)
		}
		thread.Name, _ = params["name"].(string)
		return map[string]any{}
	case "thread/read":
		thread := d.threads[threadID]
		if thread == nil {
			return rpcError("thread not found: " + threadID)
		}
		includeTurns, _ := params["includeTurns"].(bool)
		return map[string]any{"thread": d.threadJSON(thread, includeTurns), "readState": d.receiptJSONLocked(threadID)}
	case "thread/readState/update":
		return d.updateReadStateLocked(threadID, params)
	case "thread/loaded/list":
		ids := make([]any, 0, len(d.loaded))
		for _, id := range d.order {
			if d.loaded[id] {
				ids = append(ids, id)
			}
		}
		return map[string]any{"data": ids}
	case "thread/list":
		included, filtered := params["includedThreadIds"].([]any)
		wanted := map[string]bool{}
		for _, id := range included {
			if id, ok := id.(string); ok {
				wanted[id] = true
			}
		}
		threads := make([]any, 0, len(d.order))
		receipts := map[string]any{}
		for index := len(d.order) - 1; index >= 0; index-- {
			if id := d.order[index]; !filtered || wanted[id] {
				threads = append(threads, d.threadJSON(d.threads[id], false))
				receipts[id] = d.receiptJSONLocked(id)
			}
		}
		return map[string]any{"data": threads, "readStates": receipts}
	case "thread/turns/list":
		thread := d.threads[threadID]
		if thread == nil {
			return rpcError("thread not found: " + threadID)
		}
		turns := make([]any, 0, len(thread.Turns))
		for index := len(thread.Turns) - 1; index >= 0; index-- {
			turns = append(turns, turnJSON(thread.Turns[index], d.loaded[threadID]))
		}
		return map[string]any{"data": turns}
	case "thread/items/list":
		data := []any{}
		if thread := d.threads[threadID]; thread != nil {
			turnID, _ := params["turnId"].(string)
			for _, turn := range thread.Turns {
				if turnID == "" || turn.ID == turnID {
					for _, item := range turnJSON(turn, d.loaded[threadID])["items"].([]any) {
						data = append(data, map[string]any{"item": item})
					}
				}
			}
		}
		return map[string]any{"data": data}
	case "turn/start":
		thread := d.threads[threadID]
		if thread == nil || !d.loaded[threadID] {
			return rpcError("thread not found: " + threadID)
		}
		if model, _ := params["model"].(string); model != "" {
			thread.Model = model
		}
		if effort, _ := params["effort"].(string); effort != "" {
			thread.Effort = effort
		}
		turn := Turn{ID: fmt.Sprintf("turn-%d", len(thread.Turns)+1), Status: "inProgress", User: inputText(params), Model: thread.Model, Effort: thread.Effort, Mode: thread.Mode}
		if mode, _ := params["collaborationMode"].(map[string]any); mode != nil {
			turn.Mode, _ = mode["mode"].(string)
		}
		thread.Turns = append(thread.Turns, turn)
		d.appendRollout(thread, map[string]any{"type": "turn_context", "payload": map[string]any{"turn_id": turn.ID, "model": turn.Model, "effort": turn.Effort, "collaboration_mode": collaborationMode(&Thread{Model: turn.Model, Effort: turn.Effort, Mode: turn.Mode})}})
		return map[string]any{"turn": turnJSON(turn, true)}
	case "thread/settings/update":
		thread := d.threads[threadID]
		if thread == nil || !d.loaded[threadID] {
			return rpcError("thread not found: " + threadID)
		}
		if model, _ := params["model"].(string); model != "" {
			thread.Model = model
		}
		if effort, _ := params["effort"].(string); effort != "" {
			thread.Effort = effort
		}
		if mode, _ := params["collaborationMode"].(map[string]any); mode != nil {
			thread.Mode, _ = mode["mode"].(string)
		}
		d.appendRollout(thread, map[string]any{"type": "event_msg", "payload": map[string]any{"type": "thread_settings_applied", "thread_settings": map[string]any{"model": thread.Model, "reasoning_effort": thread.Effort, "collaboration_mode": collaborationMode(thread)}}})
		return map[string]any{}
	case "turn/steer":
		turn := d.activeTurn(threadID)
		expected, _ := params["expectedTurnId"].(string)
		if !d.loaded[threadID] || turn == nil || turn.ID != expected {
			return rpcError("no active turn to steer")
		}
		turn.User += "\n" + inputText(params)
		return map[string]any{"turnId": turn.ID}
	case "turn/interrupt":
		turn := d.activeTurn(threadID)
		if !d.loaded[threadID] || turn == nil {
			return rpcError("no active turn to interrupt")
		}
		turn.Status = "interrupted"
		return map[string]any{}
	case "model/list":
		return map[string]any{"data": []any{}}
	}
	return map[string]any{}
}

func (d *Daemon) fill(method, threadID string, result map[string]any) {
	switch method {
	case "thread/start", "thread/resume", "thread/fork":
		thread, _ := result["thread"].(map[string]any)
		if thread == nil {
			thread = map[string]any{}
			result["thread"] = thread
		}
		if method == "thread/resume" && thread["id"] == nil {
			thread["id"] = threadID
		}
		if id, _ := thread["id"].(string); id != "" {
			d.loaded[id] = true
		}
	case "thread/read":
		thread, _ := result["thread"].(map[string]any)
		if thread == nil {
			thread = map[string]any{}
			result["thread"] = thread
		}
		if thread["id"] == nil {
			thread["id"] = threadID
		}
		if _, present := thread["originator"]; !present {
			thread["originator"] = "agenthail"
		}
		if _, present := thread["canAcceptDirectInput"]; !present {
			thread["canAcceptDirectInput"] = d.loaded[threadID]
		}
	}
}

func (d *Daemon) threadJSON(thread *Thread, includeTurns bool) map[string]any {
	status := "notLoaded"
	if d.loaded[thread.ID] {
		status = "idle"
		if d.activeTurn(thread.ID) != nil {
			status = "active"
		}
	}
	preview := ""
	if len(thread.Turns) > 0 {
		preview = thread.Turns[0].User
	}
	threadStatus := map[string]any{"type": status}
	if status == "active" {
		flags := make([]any, 0, len(thread.ActiveFlags))
		for _, flag := range thread.ActiveFlags {
			flags = append(flags, flag)
		}
		threadStatus["activeFlags"] = flags
	}
	var source any = "vscode"
	if thread.Source != nil {
		source = thread.Source
	}
	value := map[string]any{
		"id":                   thread.ID,
		"cwd":                  thread.Cwd,
		"source":               source,
		"originator":           thread.Originator,
		"preview":              preview,
		"status":               threadStatus,
		"canAcceptDirectInput": d.loaded[thread.ID],
		"recencyAt":            float64(1792300000 + len(d.order)),
	}
	if thread.Model != "" {
		value["model"] = thread.Model
	}
	if thread.Name != "" {
		value["name"] = thread.Name
	}
	if thread.Originator == "" {
		delete(value, "originator")
	}
	if includeTurns {
		turns := make([]any, 0, len(thread.Turns))
		for _, turn := range thread.Turns {
			turns = append(turns, turnJSON(turn, d.loaded[thread.ID]))
		}
		value["turns"] = turns
	}
	return value
}

// turnJSON lists a turn as Codex does: an interrupted turn read by a process
// that has not loaded its thread may still be running there, so it has no
// completedAt.
func turnJSON(turn Turn, loaded bool) map[string]any {
	items := []any{map[string]any{"id": turn.ID + "-user", "type": "userMessage", "content": []any{map[string]any{"type": "text", "text": turn.User}}}}
	if turn.Assistant != "" {
		items = append(items, map[string]any{"id": turn.ID + "-reply", "type": "agentMessage", "phase": "final_answer", "text": turn.Assistant})
	}
	value := map[string]any{"id": turn.ID, "status": turn.Status, "items": items, "completedAt": nil}
	if turn.Status != "inProgress" && (turn.Status != "interrupted" || loaded) {
		ended := turn.CompletedAt
		if ended.IsZero() {
			ended = time.Now()
		}
		value["completedAt"] = ended.Unix()
	}
	return value
}

func (d *Daemon) LoadedIDs() []string {
	d.mu.Lock()
	defer d.mu.Unlock()
	ids := make([]string, 0, len(d.loaded))
	for id := range d.loaded {
		ids = append(ids, id)
	}
	sort.Strings(ids)
	return ids
}
