package claudesurface

import (
	"context"
	"errors"
	"fmt"
	"os"
	"strings"
	"syscall"
	"time"

	"github.com/zm2231/agenthail/internal/claudepeer"
	"github.com/zm2231/agenthail/internal/peerbridge"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/transcript"
)

func (c *Claude) peerSocket(ctx context.Context, record map[string]any) string {
	path := transcript.String(record, "messagingSocketPath")
	pid, _ := record["pid"].(float64)
	if pid <= 0 || !claudepeer.ClaudeSocket(path, int(pid)) {
		return ""
	}
	info, err := os.Lstat(path)
	if err != nil || info.Mode()&os.ModeSocket == 0 {
		return ""
	}
	stat, ok := info.Sys().(*syscall.Stat_t)
	if !ok || stat.Uid != uint32(os.Getuid()) {
		return ""
	}
	if !claudeRecordLive(record) {
		return ""
	}
	return path
}

func sameClaudeProcessStart(version, recorded, actual string) bool {
	return sameClaudeProcessStartInLocation(version, recorded, actual, time.Local)
}

func sameClaudeProcessStartInLocation(version, recorded, actual string, localLocation *time.Location) bool {
	var major, minor, patch int
	if n, err := fmt.Sscanf(version, "%d.%d.%d", &major, &minor, &patch); err != nil || n != 3 {
		return false
	}
	recordedLocation := localLocation
	if major > 2 || major == 2 && (minor > 1 || minor == 1 && patch >= 267) {
		recordedLocation = time.UTC
	}
	recordedAt, recordedErr := time.ParseInLocation(psStartLayout, strings.TrimSpace(recorded), recordedLocation)
	actualAt, actualErr := time.ParseInLocation(psStartLayout, strings.TrimSpace(actual), time.UTC)
	return recordedErr == nil && actualErr == nil && recordedAt.Equal(actualAt)
}

func (c *Claude) sendPeer(ctx context.Context, session *surface.Session, message string) (*surface.SendResult, error) {
	_, record, found := c.pidRecord(session.PID)
	if !found {
		return nil, surface.DeliveryUnavailable(fmt.Errorf("Claude process %d has no session record", session.PID))
	}
	if session.ID != transcript.String(record, "sessionId") {
		return nil, surface.DeliveryTerminal(fmt.Errorf("Claude PID no longer belongs to this session"), surface.DeliveryTargetMissing)
	}
	socket := c.peerSocket(ctx, record)
	if socket == "" {
		return nil, surface.DeliveryUnavailable(fmt.Errorf("Claude messaging socket is unavailable"))
	}
	source := surface.SourceSessionID(ctx)
	sender, senderSocket, native, err := c.nativeCaller(ctx, source)
	ambiguous := errors.Is(err, errSenderInSeveralProcesses)
	if err != nil && !ambiguous {
		return nil, err
	}
	if ambiguous || source == "" || source == surface.CLISessionID {
		if err := c.refuseUnknownSender(ctx, session, ambiguous); err != nil {
			return nil, err
		}
	}
	var result *surface.SendResult
	if native {
		result, err = claudepeer.SendNative(ctx, c.home, *sender, senderSocket, socket, c.permissionClass(ctx, sender), message)
	} else {
		result, err = peerbridge.Send(ctx, c.home, source, socket, message)
	}
	if err == nil && result != nil && result.Notice == "" {
		result.Notice = c.peerHoldNotice(ctx, session, result.FromMode)
	}
	return result, err
}

var errSenderInSeveralProcesses = errors.New("the sender's Claude session runs in more than one process")

func (c *Claude) settingsRoot(target *surface.Session) string {
	root := c.knownRoot(target.ID)
	if root == "" {
		if roots, err := surface.ClaudeConfigRoots(c.home); err == nil && len(roots) > 0 {
			root = roots[0]
		}
	}
	return root
}

// PeerHoldDeadline is how long target's Claude keeps a message it held, or
// false when it keeps it until someone answers. Only a session the Claude host
// runs has an environment Agenthail knows: the daemon's.
func (c *Claude) PeerHoldDeadline(target *surface.Session) (time.Duration, bool) {
	timeout := ""
	if claudeHosted(target) {
		for _, entry := range claudeCommandEnv(c.home) {
			if value, ok := strings.CutPrefix(entry, "CLAUDE_CODE_USER_DIALOG_TIMEOUT_MS="); ok {
				timeout = value
			}
		}
	}
	return surface.ClaudeHoldDeadline(c.settingsRoot(target), timeout)
}

// refuseUnknownSender refuses before sending what Claude would hold and let
// expire: a message whose sender's mode nobody can state, to a session the
// Claude host runs without permission prompts under Claude's default policy.
// Stating a mode for such a sender would let any process past that policy.
func (c *Claude) refuseUnknownSender(ctx context.Context, target *surface.Session, ambiguous bool) error {
	if !claudeHosted(target) || c.permissionClass(ctx, target) != "bypass" {
		return nil
	}
	if surface.ReadClaudeInbound(c.settingsRoot(target), target.Cwd).Value != "" {
		return nil
	}
	why := "this sender has no session identity; send from a session (--from <session>) or from the Agenthail app"
	if ambiguous {
		why = "this sender's Claude session runs in more than one process, so its permission mode is unknown; send from a session with one process or from the Agenthail app"
	}
	return surface.DeliveryTerminal(errors.New("this session runs without permission prompts and "+why), surface.DeliveryAccessDenied)
}

// Without a setting, Claude holds a message whose sender's mode differs from the session's.
func (c *Claude) peerHoldNotice(ctx context.Context, target *surface.Session, fromMode string) string {
	inbound := surface.ReadClaudeInbound(c.settingsRoot(target), target.Cwd)
	switch inbound.Value {
	case "accept":
		return ""
	case "refuse":
		return fmt.Sprintf("Claude refuses this message: crossSessionInbound is refuse in %s, so it never reaches the model.", inbound.Path)
	case "hold":
		if claudeHosted(target) {
			return fmt.Sprintf("Claude holds this message: crossSessionInbound is hold in %s, and a hosted session has no prompt to approve it, so it expires. You are told when it does.", inbound.Path)
		}
		return fmt.Sprintf("Claude holds this message until the person approves it in that session's terminal: crossSessionInbound is hold in %s.", inbound.Path)
	}
	if !claudeHosted(target) {
		return "If this session runs in a different permission mode than the sender, Claude holds the message until the person approves it in that session's terminal."
	}
	mode := c.permissionClass(ctx, target)
	if mode == "" || (mode == "bypass") == (fromMode == "bypass") {
		return ""
	}
	return "Claude holds this message: the sender and the session run in different permission modes, and a hosted session has no prompt to approve it, so it expires. You are told when it does."
}

// nativeCaller finds the sender's own messaging socket. The source carries
// only a session id, so when several live processes share it the sender's
// process is unknown and the reply is addressed to the session instead.
func (c *Claude) nativeCaller(ctx context.Context, id string) (*surface.Session, string, bool, error) {
	if id == "" {
		return nil, "", false, nil
	}
	processes, err := c.processes(ctx)
	if err != nil {
		return nil, "", false, err
	}
	var sender *surface.Session
	var record map[string]any
	for _, process := range processes {
		if process.session.ID != id || process.session.Transport != "uds" {
			continue
		}
		candidate, present := c.peerRecord(process.session.PID)
		if !present || transcript.String(candidate, "agenthail") != "" {
			continue
		}
		if sender != nil {
			return nil, "", false, errSenderInSeveralProcesses
		}
		session := process.session
		sender, record = &session, candidate
	}
	if sender == nil {
		return nil, "", false, nil
	}
	socket := c.peerSocket(ctx, record)
	if socket == "" {
		return nil, "", false, surface.DeliveryUnavailable(fmt.Errorf("Claude sender messaging socket is unavailable"))
	}
	return sender, socket, true, nil
}

// PeerSocketSession is the session whose live Claude process listens on the
// peer address Claude reports a message came from, or "" when no single
// Claude session of the person's does.
func (c *Claude) PeerSocketSession(ctx context.Context, from string) string {
	path, ok := strings.CutPrefix(from, "uds:")
	if !ok || path == "" {
		return ""
	}
	_, records, err := c.records()
	if err != nil {
		return ""
	}
	session := ""
	for _, record := range records {
		if c.peerSocket(ctx, record.fields) != path {
			continue
		}
		id := transcript.String(record.fields, "sessionId")
		if session != "" && session != id {
			return ""
		}
		session = id
	}
	return session
}

// permissionClass is how the sender runs, in the terms Claude's peer policy
// uses, read live from the host that runs it. Only the host knows a session's
// current mode; Claude records none beside its socket, and a transcript's mode
// is the one its last prompt ran in. A plan session counts as bypassing only
// when Claude allows bypassing, which the host cannot see, so its class and
// that of every session no host runs is unknown.
func (c *Claude) permissionClass(ctx context.Context, sender *surface.Session) string {
	c.host.forget()
	listed, ok := c.host.session(ctx, sender.ID, sender.PID)
	if !ok {
		return ""
	}
	switch listed.PermissionMode {
	case "bypassPermissions":
		return "bypass"
	case "default", "acceptEdits", "auto", "dontAsk", "manual":
		return "prompting"
	}
	return ""
}

func (c *Claude) peerRecord(pid int) (map[string]any, bool) {
	_, record, found := c.pidRecord(pid)
	return record, found
}

// idleSince reports when the session's Claude process last recorded going
// idle. Claude writes turn_duration only in its interactive CLI, so a final
// end_turn block of a session run through the SDK stays closing until another
// record follows; the process records idle once it has written every block of
// that message.
func (c *Claude) idleSince(sess *surface.Session) (time.Time, bool) {
	if sess == nil || sess.ID == "" {
		return time.Time{}, false
	}
	if claudeHosted(sess) {
		// The record stays busy while a background agent runs after the
		// turn; the host saw the turn's result.
		ctx, cancel := context.WithTimeout(context.Background(), claudeHostListTimeout)
		listed, ok := c.host.session(ctx, sess.ID, sess.PID)
		cancel()
		if ok && listed.Turn == "ended" && listed.State == "idle" && !listed.IdleSince.IsZero() {
			return listed.IdleSince, true
		}
	}
	var record map[string]any
	if candidate, found := c.peerRecord(sess.PID); sess.PID > 0 && found && transcript.String(candidate, "sessionId") == sess.ID {
		record = candidate
	} else if _, records, err := c.records(); err == nil {
		for _, candidate := range records {
			if transcript.String(candidate.fields, "sessionId") == sess.ID {
				record = candidate.fields
				break
			}
		}
	}
	updated, _ := record["statusUpdatedAt"].(float64)
	if transcript.String(record, "status") != "idle" || updated <= 0 {
		return time.Time{}, false
	}
	return time.UnixMilli(int64(updated)), true
}

// settledAfter reports whether the session's process went idle no earlier
// than at, the time a closing turn wrote its end_turn block.
func (c *Claude) settledAfter(sess *surface.Session, at time.Time) bool {
	idle, found := c.idleSince(sess)
	return found && !at.IsZero() && !idle.Before(at)
}

func nativeClaudeOnly(session *surface.Session) bool {
	return session.Transport == "uds" && session.Bridge == ""
}
