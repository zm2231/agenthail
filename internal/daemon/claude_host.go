package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"path/filepath"
	"strings"
	"sync"
	"time"

	"github.com/zm2231/agenthail/internal/buildinfo"
	"github.com/zm2231/agenthail/internal/claudehost"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

const (
	claudeHostCheckInterval    = 30 * time.Second
	claudeHostEnsureTimeout    = 45 * time.Second
	claudeHostWatchRetryWait   = 2 * time.Second
	claudeHostReconnectTimeout = 30 * time.Second
)

var claudeHostReconnectRetry = time.Second

func (d *Daemon) SetClaudeHost(manager *claudehost.Manager) {
	d.claudeHost = manager
}

// SetBuild names the build this daemon runs, for clients that compare it with
// their own.
func (d *Daemon) SetBuild(build buildinfo.Identity) {
	d.build = build
}

// superviseClaudeHost keeps one host of this build running: it attaches to a
// running host on start, starts one when none answers, and after an update
// retires the older host and starts this build's at once. A retiring host
// keeps serving its sessions, so its requests are followed until it exits.
func (d *Daemon) superviseClaudeHost(ctx context.Context) {
	if d.claudeHost == nil {
		return
	}
	var watchers sync.WaitGroup
	defer watchers.Wait()
	watchers.Add(1)
	go func() {
		defer watchers.Done()
		d.watchClaudeHostRequests(ctx)
	}()
	retiring := map[string]bool{}
	var retiringMu sync.Mutex
	ticker := time.NewTicker(claudeHostCheckInterval)
	defer ticker.Stop()
	var last claudeHostCheck
	reconnect := d.reconnectEachHostPID(ctx, &watchers)
	for {
		last = d.checkClaudeHost(ctx, last)
		if last.status == "running" {
			reconnect(last.pid, d.claudeHost.Client())
			d.followCurrentClaudeHost(ctx)
		}
		for _, host := range d.claudeHost.Client().Retiring() {
			retiringMu.Lock()
			watching := retiring[host.Socket]
			retiring[host.Socket] = true
			retiringMu.Unlock()
			if watching {
				continue
			}
			watchers.Add(1)
			go func(host claudehost.Client) {
				defer watchers.Done()
				d.watchRetiringClaudeHost(ctx, host)
				retiringMu.Lock()
				delete(retiring, host.Socket)
				retiringMu.Unlock()
			}(host)
		}
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
		}
	}
}

type claudeHostListing interface{ HostChanged() }

// claudeHostChanged drops the Claude surface's cached host listing, then asks
// for a catalog pass that reads the host again.
func (d *Daemon) claudeHostChanged() {
	if listing, ok := d.adapters().ForSurface(surface.KindClaude).(claudeHostListing); ok {
		listing.HostChanged()
	}
	d.requestCatalogDiscovery()
}

// watchClaudeHostRequests asks for a catalog pass whenever the host opens or
// resolves a request, or a session's background tasks or context window change,
// so a session shows them as soon as Claude reports it rather than at
// the next scheduled pass. A dropped subscription may
// mean a new host, which numbers its events from the start again, so the
// next one reads the host's whole buffer; repeated passes coalesce.
func (d *Daemon) watchClaudeHostRequests(ctx context.Context) {
	client := claudehost.NewClient(d.claudeHost.Home)
	var after uint64
	for ctx.Err() == nil {
		subscription, cancel := context.WithCancel(ctx)
		start, _ := client.Follow(subscription, after, func(hello claudehost.Hello) {
			d.claudeHostFollowed.set(hello.PID, cancel)
		}, func(event claudehost.Event) {
			d.recordPeerHold(event)
			if event.Kind == "request_opened" || event.Kind == "request_resolved" || event.Kind == "tasks" || event.Kind == "context" {
				d.claudeHostChanged()
			}
		})
		d.claudeHostFollowed.set(0, nil)
		cancel()
		if start.Gap {
			after = start.Seq
			d.claudeHostChanged()
			continue
		}
		after = 0
		select {
		case <-ctx.Done():
		case <-time.After(claudeHostWatchRetryWait):
		}
	}
}

type claudeHostFollow struct {
	mu     sync.Mutex
	pid    int
	cancel context.CancelFunc
}

func (f *claudeHostFollow) set(pid int, cancel context.CancelFunc) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.pid, f.cancel = pid, cancel
}

func (f *claudeHostFollow) followed() int {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.pid
}

func (f *claudeHostFollow) drop(pid int) bool {
	f.mu.Lock()
	defer f.mu.Unlock()
	if f.pid == 0 || f.pid != pid {
		return false
	}
	f.cancel()
	f.pid, f.cancel = 0, nil
	return true
}

// A host that retires while the watcher subscribes may keep the subscription, leaving the current host unowned until its grace ends.
func (d *Daemon) followCurrentClaudeHost(ctx context.Context) {
	followed := d.claudeHostFollowed.followed()
	if followed == 0 {
		return
	}
	helloCtx, cancel := context.WithTimeout(ctx, time.Second)
	current, err := d.claudeHost.Client().Hello(helloCtx)
	cancel()
	if err != nil || current.PID == followed {
		return
	}
	if d.claudeHostFollowed.drop(followed) {
		d.log.Printf("Claude host: the request watcher was following pid %d, not the current pid %d; moving it", followed, current.PID)
	}
}

// watchRetiringClaudeHost follows a retiring host's requests until it exits.
// Its exit ends the requests it held, so the catalog is read again then. A
// host that stops answering is still followed, since it may answer again.
func (d *Daemon) watchRetiringClaudeHost(ctx context.Context, host claudehost.Client) {
	d.log.Printf("Claude host: following the retiring host on %s until its sessions close", host.Socket)
	d.wakeIdleCompaction()
	var after uint64
	silent := false
	reconnected := false
	var reconnecting sync.WaitGroup
	defer reconnecting.Wait()
	reconnectCtx, stopReconnect := context.WithCancel(ctx)
	defer stopReconnect()
	for ctx.Err() == nil {
		helloCtx, cancel := context.WithTimeout(ctx, time.Second)
		_, err := host.Hello(helloCtx)
		cancel()
		if err != nil && host.Gone() {
			break
		}
		if err == nil && !reconnected {
			reconnected = true
			reconnecting.Go(func() { d.reconnectClaudeMCP(reconnectCtx, host) })
		}
		if err != nil && !silent && ctx.Err() == nil {
			d.log.Printf("Claude host: the retiring host on %s is not answering: %s", host.Socket, err)
		}
		if err == nil && silent {
			d.log.Printf("Claude host: the retiring host on %s answers again", host.Socket)
		}
		silent = err != nil
		if err == nil {
			start, _ := host.Subscribe(ctx, after, func(event claudehost.Event) {
				after = event.Seq
				d.recordPeerHold(event)
				if event.Kind == "retired" {
					d.relayRetiredNotice(host, event)
				}
				if event.Kind == "request_opened" || event.Kind == "request_resolved" || event.Kind == "tasks" || event.Kind == "exited" || event.Kind == "context" {
					d.claudeHostChanged()
				}
				if event.Kind == "state" || event.Kind == "request_resolved" || event.Kind == "tasks" || event.Kind == "context" {
					d.wakeIdleCompaction()
				}
			})
			if start.Gap {
				after = start.Seq
				d.claudeHostChanged()
				continue
			}
		}
		select {
		case <-ctx.Done():
		case <-time.After(claudeHostWatchRetryWait):
		}
	}
	if ctx.Err() == nil {
		d.log.Printf("Claude host: the retiring host on %s has exited", host.Socket)
		d.claudeHostChanged()
	}
}

// The current host keeps one socket path across replacements, so a new pid ends the previous host's reconnect before starting its own.
func (d *Daemon) reconnectEachHostPID(ctx context.Context, watchers *sync.WaitGroup) func(int, claudehost.Client) {
	pid, stop := 0, context.CancelFunc(func() {})
	return func(next int, host claudehost.Client) {
		if next == pid {
			return
		}
		stop()
		pid = next
		var attempt context.Context
		attempt, stop = context.WithCancel(ctx)
		watchers.Go(func() { d.reconnectClaudeMCP(attempt, host) })
	}
}

// Claude stops retrying the agenthail MCP server soon after the daemon goes away, so each host it can reach again reconnects it at once.
func (d *Daemon) reconnectClaudeMCP(ctx context.Context, host claudehost.Client) {
	wait := claudeHostReconnectRetry
	reported := false
	for {
		call, cancel := context.WithTimeout(ctx, claudeHostReconnectTimeout)
		done, err := host.ReconnectMCP(call)
		cancel()
		if ctx.Err() != nil || host.Gone() || err != nil && strings.Contains(err.Error(), "unknown method") {
			return
		}
		for _, id := range done.Reconnected {
			d.log.Printf("Claude host: reconnected the agenthail tools in %s", d.resolveDisplay(id))
		}
		if err == nil && len(done.Failed) == 0 {
			return
		}
		if !reported {
			reported = true
			if err != nil {
				d.log.Printf("Claude host: reconnect the agenthail tools on %s, trying again: %s", host.Socket, err)
			}
			for _, failed := range done.Failed {
				d.log.Printf("Claude host: reconnect the agenthail tools in %s, trying again: %s", d.resolveDisplay(failed.ID), failed.Error)
			}
		}
		select {
		case <-ctx.Done():
			return
		case <-time.After(wait):
		}
		wait = min(wait*2, 30*claudeHostReconnectRetry)
	}
}

// relayRetiredNotice queues for a session the notice its retiring host wrote
// when it closed the session with background tasks still running. Delivering
// it resumes the session on the current host.
func (d *Daemon) relayRetiredNotice(host claudehost.Client, event claudehost.Event) {
	if event.SessionID == "" || event.Notice == "" {
		return
	}
	key := fmt.Sprintf("host-retired:%s:%s:%d", filepath.Base(host.Socket), event.SessionID, event.Seq)
	if _, err := d.Registry.QueueMessageWithOptions(event.SessionID, event.Notice, key, surface.SendOptions{SourceSessionID: surface.SystemSessionID}); err != nil && !errors.Is(err, registry.ErrSessionArchived) {
		d.log.Printf("Claude host: tell %s which background tasks its move stopped: %s", d.resolveDisplay(event.SessionID), err)
	}
}

type claudeHostCheck struct {
	status string
	pid    int
}

// checkClaudeHost ensures the host runs and logs what changed since the last
// check. A host that was running and is replaced by another one exited
// without being asked to, so the log names both and where the old one wrote.
func (d *Daemon) checkClaudeHost(ctx context.Context, last claudeHostCheck) claudeHostCheck {
	ensureCtx, cancel := context.WithTimeout(ctx, claudeHostEnsureTimeout)
	defer cancel()
	check := claudeHostCheck{status: "running"}
	client, err := d.claudeHost.Ensure(ensureCtx)
	if err == nil {
		var hello claudehost.Hello
		hello, err = client.Hello(ensureCtx)
		check.pid = hello.PID
	}
	if err != nil {
		check.status = err.Error()
	}
	if ctx.Err() != nil {
		return last
	}
	if last.status == "running" && check.status == "running" && check.pid != last.pid {
		d.log.Printf("Claude host: pid %d is gone and pid %d now runs; see %s", last.pid, check.pid, d.claudeHost.LogPath())
	}
	if check.status != last.status {
		d.log.Printf("Claude host: %s", check.status)
	}
	return check
}

// peerHold is what Claude reports when its inbound policy parks a message
// instead of passing it to the model, and when it later releases or drops it.
type peerHold struct {
	Type        string `json:"type"`
	Subtype     string `json:"subtype"`
	State       string `json:"state"`
	Cause       string `json:"cause"`
	Outcome     string `json:"outcome"`
	MessageUUID string `json:"message_uuid"`
	From        string `json:"from"`
}

type claudePeerSockets interface {
	PeerSocketSession(ctx context.Context, from string) string
}

func (d *Daemon) peerSender(from string, at time.Time) (string, error) {
	if sockets, ok := d.adapters().ForSurface(surface.KindClaude).(claudePeerSockets); ok {
		ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
		defer cancel()
		if sender := sockets.PeerSocketSession(ctx, from); sender != "" {
			return sender, nil
		}
	}
	path, ok := strings.CutPrefix(from, "uds:")
	if !ok {
		return "", nil
	}
	return d.Registry.PeerRelaySession(path, at)
}

// recordPeerHold keeps a delivery's state equal to what the target's Claude
// did with it, so a held message is a problem rather than a silent loss.
func (d *Daemon) recordPeerHold(event claudehost.Event) {
	if event.Kind != "sdk" || d.Registry == nil {
		return
	}
	var hold peerHold
	if json.Unmarshal(event.Message, &hold) != nil || hold.Type != "system" || hold.Subtype != "peer_message_hold" || hold.MessageUUID == "" {
		return
	}
	message := registry.PeerMessage{MsgID: hold.MessageUUID, TargetSessionID: event.SessionID}
	var changed bool
	var err error
	switch hold.State {
	case "held":
		changed, err = d.Registry.HoldPeerMessage(message, registry.PeerHeldReason(hold.Cause))
		if err == nil && !changed {
			changed, err = d.peerReportFromSender(event, hold)
		}
	case "released":
		changed, err = d.Registry.ReleasePeerMessage(message)
	case "dropped":
		changed, err = d.Registry.DropPeerMessage(message, registry.PeerDroppedReason(hold.Outcome))
		if err == nil && !changed {
			changed, err = d.peerReportFromSender(event, hold)
		}
	}
	if err != nil {
		d.log.Printf("record a message Claude %s for %s: %s", hold.State, event.SessionID, err)
	}
	if !changed {
		return
	}
	d.tellDeliveryAsks()
	if err := d.catalog.flushCommitted(); err != nil {
		d.log.Printf("publish delivery ask: %s", err)
	}
	d.publishEvent("state.changed", event.SessionID, map[string]string{"source": "delivery-ask"})
}

// recordTerminalPeerHolds places the holds a session in a terminal wrote
// into its transcript, which name only the address the message came from and
// when, the way peerReportFromSender places a host's report. Each is placed
// once.
func (d *Daemon) recordTerminalPeerHolds(sessionID string, holds []surface.PeerHold) {
	var placed time.Time
	if last, ok := d.terminalPeerHolds.Load(sessionID); ok {
		placed = last.(time.Time)
	}
	changed := false
	for _, hold := range holds {
		if !hold.At.After(placed) || time.Since(hold.At) > registry.DeliveryTurnWatch {
			continue
		}
		placed = hold.At
		sender, err := d.peerSender(hold.From, hold.At)
		if err != nil || sender == "" {
			if err != nil {
				d.log.Printf("place a message %s held: %s", d.resolveDisplay(sessionID), err)
			}
			continue
		}
		match, err := d.Registry.HoldPeerMessageFromSender(sender, sessionID, hold.At, registry.PeerHeldInTerminal)
		if err != nil {
			d.log.Printf("record a message %s held: %s", d.resolveDisplay(sessionID), err)
			continue
		}
		changed = changed || match != registry.PeerHoldUnmatched
	}
	d.terminalPeerHolds.Store(sessionID, placed)
	if !changed {
		return
	}
	d.tellDeliveryAsks()
	if err := d.catalog.flushCommitted(); err != nil {
		d.log.Printf("publish delivery ask: %s", err)
	}
	d.publishEvent("state.changed", sessionID, map[string]string{"source": "delivery-ask"})
}

// peerReportFromSender places a hold or drop Claude reported under its own id
// for the message, which since Claude 2.1.325 is never the delivery's, by the
// sender's peer address instead: the socket of the Claude session that sent
// it, or the reply relay Agenthail sent it from for a session that is not
// Claude. Claude's receipt never reaches such a relay, since Claude sends it
// only to the process that connected, which is the relay's peer worker.
func (d *Daemon) peerReportFromSender(event claudehost.Event, hold peerHold) (bool, error) {
	if event.At <= 0 {
		return false, nil
	}
	known, err := d.Registry.PeerMessageKnown(registry.PeerMessage{MsgID: hold.MessageUUID, TargetSessionID: event.SessionID})
	if err != nil || known {
		return false, err
	}
	at := time.UnixMilli(event.At)
	sender, err := d.peerSender(hold.From, at)
	if err != nil || sender == "" {
		return false, err
	}
	if hold.State == "dropped" {
		return d.Registry.DropPeerMessageFromSender(sender, event.SessionID, at, registry.PeerDroppedReason(hold.Outcome))
	}
	match, err := d.Registry.HoldPeerMessageFromSender(sender, event.SessionID, at, registry.PeerHeldReason(hold.Cause))
	return match != registry.PeerHoldUnmatched, err
}
