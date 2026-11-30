package claudesurface

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"log"
	"os"
	"path/filepath"
	"strings"
	"syscall"
	"time"

	"github.com/zm2231/agenthail/internal/claudehost"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/transcript"
)

// claudeConversation is what Claude's own records say about one conversation:
// a process Agenthail can deliver to, whether any process holds it, and its
// background job.
var claudeResumeListTimeout = 10 * time.Second

type claudeConversation struct {
	reachable *surface.Session
	alive     bool
	job       *claudeBackground
}

type reached struct {
	started bool
	moved   *surface.FolderMove
}

func (r reached) notice(result *surface.SendResult) *surface.SendResult {
	if r.moved != nil && result != nil && result.Notice == "" {
		result.Notice = r.moved.Notice()
	}
	return result
}

// reach points sess at a live process of its conversation that can take a
// message, resuming the conversation in the Claude host when no process holds
// it. A conversation whose folder is gone resumes in the folder
// surface.FallbackFolder names, or is refused. A conversation held by a
// process that cannot take messages yet returns a held delivery, and a resume
// whose result is uncertain returns an unknown outcome. It reports whether it
// started a process and the folder it moved to.
func (c *Claude) reach(ctx context.Context, sess *surface.Session) (reached, error) {
	if c.reachableAsIs(ctx, sess) {
		return reached{}, nil
	}
	conversation := sess.ID
	if conversation == "" || strings.ContainsAny(conversation, `/\`) || strings.HasPrefix(conversation, ".") {
		return reached{}, surface.DeliveryTerminal(fmt.Errorf("Claude session %q is not a conversation id", sess.ID), surface.DeliveryTargetMissing)
	}
	unlock, err := c.lockToDeliver(ctx, conversation)
	if err != nil {
		return reached{}, deliveryError(err)
	}
	defer unlock()
	if c.movedAway(conversation) {
		return reached{}, surface.DeliveryUnavailable(fmt.Errorf("%w: Claude conversation %s moved to another host", surface.ErrDeliveryHeld, conversation))
	}
	state, err := c.conversation(ctx, conversation, sessionPin(sess))
	if err != nil {
		return reached{}, deliveryError(err)
	}
	if state.reachable != nil {
		adoptClaudeProcess(sess, state.reachable)
		return reached{}, nil
	}
	if state.alive {
		return reached{}, surface.DeliveryUnavailable(fmt.Errorf("%w: a process holds Claude conversation %s without a messaging socket or Remote Control", surface.ErrDeliveryHeld, conversation))
	}
	cwd := sess.Cwd
	if state.job != nil && state.job.Cwd != "" {
		cwd = state.job.Cwd
	}
	if cwd == "" {
		cwd = claudeTranscriptCwd(sess.Transcript)
	}
	if cwd == "" {
		return reached{}, surface.DeliveryTerminal(fmt.Errorf("Claude conversation %s has no known working directory to resume in", conversation), surface.DeliveryTargetMissing)
	}
	if err := c.recordedRootGone(sess); err != nil {
		return reached{}, err
	}
	var out reached
	why, options := "no running process holds it", claudehost.OpenRequest{}
	if surface.FolderGone(cwd) {
		move, err := c.fallbackFolder(conversation, cwd)
		if err != nil {
			return reached{}, err
		}
		cwd, out.moved = move.Into, &move
		why, options.Preface = "no running process holds it and its folder "+move.Gone+" is gone", move.Line()
	}
	resumed, err := c.resumeAs(ctx, conversation, cwd, why, options)
	if err != nil {
		return reached{}, err
	}
	adoptClaudeProcess(sess, resumed)
	out.started = true
	return out, nil
}

func (c *Claude) fallbackFolder(conversation, cwd string) (surface.FolderMove, error) {
	var roots []string
	if c.folderBounds != nil {
		var err error
		if roots, err = c.folderBounds(conversation); err != nil {
			return surface.FolderMove{}, surface.DeliveryUnavailable(fmt.Errorf("read the folders Claude conversation %s may work in: %w", conversation, err))
		}
	}
	move, err := surface.FallbackFolder(cwd, c.home, roots)
	if err != nil {
		return surface.FolderMove{}, surface.DeliveryTerminal(err, surface.DeliveryTargetMissing)
	}
	return move, nil
}

// recordedRootGone refuses to start a stopped conversation whose transcript
// lay in a config root that no longer exists, so a resume never starts it in
// another root, or in a new signed-out one at the same path.
func (c *Claude) recordedRootGone(sess *surface.Session) error {
	if sess.Transcript == "" {
		return nil
	}
	root := claudeTranscriptRoot(sess.Transcript)
	if _, err := os.Stat(root); !os.IsNotExist(err) {
		return nil
	}
	return surface.DeliveryTerminal(surface.ClaudeRootMissingError{Root: root, Config: surface.AgenthailConfigPath(c.home)}, surface.DeliveryTargetMissing)
}

// reachRunning points sess at a running process of its conversation that has
// Remote Control, which slash commands need. It never resumes one: a resumed
// conversation runs in the Claude host, which has no Remote Control.
func (c *Claude) reachRunning(ctx context.Context, sess *surface.Session) error {
	if c.reachableAsIs(ctx, sess) {
		return nil
	}
	state, err := c.conversation(ctx, sess.ID, sessionPin(sess))
	if err != nil {
		return deliveryError(err)
	}
	if state.reachable == nil || state.reachable.Bridge == "" {
		return fmt.Errorf("%w: Claude conversation %s has no running process with Remote Control", surface.ErrUnsupported, sess.ID)
	}
	adoptClaudeProcess(sess, state.reachable)
	return nil
}

// NeedsWake reports whether a send to sess would first have to find or resume
// a process for its conversation.
func (c *Claude) NeedsWake(ctx context.Context, sess *surface.Session) bool {
	return !c.reachableAsIs(ctx, sess)
}

// reachableAsIs reports whether sess is attached to a live process that
// still holds its conversation and offers the transport sess would use. It
// refreshes the Remote Control attachment from that process's record.
func (c *Claude) reachableAsIs(ctx context.Context, sess *surface.Session) bool {
	if sess.HolderPID > 0 {
		sess.PID = sess.HolderPID
		sess.PIDIdentity, _ = processIdentity(sess.PID)
	}
	if !claudeProcessAlive(sess.PID) {
		return false
	}
	record, ok := c.peerRecord(sess.PID)
	if !ok || transcript.String(record, "sessionId") != sess.ID || sess.HolderStart != "" && recordStart(record) != sess.HolderStart {
		return false
	}
	sess.Bridge = c.recordBridge(record)
	if sess.Transport == "uds" {
		return c.peerSocket(ctx, record) != ""
	}
	return claudeHosted(sess) || sess.Bridge != ""
}

func (c *Claude) RefreshRoute(ctx context.Context, sess *surface.Session) {
	read := *sess
	c.reachableAsIs(ctx, &read)
	// reachableAsIs replaces Bridge only once it has read the live process's
	// own record, so a dead or reassigned process leaves it as stored.
	sess.Bridge = read.Bridge
}

// conversation reads which processes hold a conversation. Session records
// show processes that have initialized; the background catalog also shows a
// job that is still starting and has not written its record.
func (c *Claude) conversation(ctx context.Context, id string, pin claudePin) (claudeConversation, error) {
	var state claudeConversation
	process, alive, err := c.conversationProcess(ctx, id, pin)
	if err != nil {
		state.alive = alive
		return state, err
	}
	state.reachable, state.alive = process, alive
	if alive {
		return state, nil
	}
	root, err := c.conversationRoot(ctx, id)
	if err != nil {
		return state, err
	}
	jobs, err := c.backgroundJobs(ctx, root)
	if err != nil {
		return state, err
	}
	for _, job := range jobs {
		if job.Kind != "background" || job.SessionID != id {
			continue
		}
		job := job.claudeBackground
		state.job = &job
		if claudeProcessAlive(job.PID) || job.State == "starting" {
			state.alive = true
		}
	}
	return state, nil
}

// conversationProcess returns the reachable process that holds a
// conversation, and whether any live process holds it. pin, when set, names
// the holder; a conversation several processes hold is refused without one.
// A holder whose record this read could not decode is unknown, so a
// conversation no readable record holds is held rather than reported free.
func (c *Claude) conversationProcess(ctx context.Context, id string, pin claudePin) (*surface.Session, bool, error) {
	read := c.scanRecords(ctx)
	if read.err != nil {
		return nil, false, read.err
	}
	records := read.records
	holders := holderRecords(records, id)
	shared := len(holders) > 1
	if pin.pid > 0 {
		var pinned []map[string]any
		for _, record := range holders {
			if pin.matches(record) {
				pinned = append(pinned, record)
			}
		}
		if len(pinned) == 0 {
			return nil, false, pin.missing(id, read.unreadable)
		}
		holders = pinned
	} else if len(holders) > 1 {
		return nil, true, refuseSharedConversation(id, holders)
	}
	if len(holders) == 0 {
		if len(read.unreadable) > 0 {
			return nil, false, refuseUnknownHolders(id, read.unreadable)
		}
		return nil, false, nil
	}
	process, ok := c.process(ctx, claudeSessionRecord{root: holderRoot(records, holders[0]), fields: holders[0], readAt: read.readAt}, read.transcripts)
	if !ok {
		return nil, true, nil
	}
	if shared {
		process.session.HolderPID, process.session.HolderStart = pin.pid, recordStart(holders[0])
	}
	c.enrich(ctx, &process)
	return &process.session, true, nil
}

// deliveryError keeps a delivery classification the lookup already made and
// marks any other lookup failure as a delivery that did not start.
func deliveryError(err error) error {
	if surface.IsDeliveryUnavailable(err) || surface.IsDeliveryTerminal(err) || surface.IsDeliveryOutcomeUnknown(err) {
		return err
	}
	return surface.DeliveryUnavailable(err)
}

// resume opens the conversation in the Claude host, under the config root
// that holds it, and waits until its process is listed. A process from an
// earlier host that still runs holds the conversation, and a Claude that
// fails to start has refused it.
func (c *Claude) resume(ctx context.Context, conversation, cwd, why string) (*surface.Session, error) {
	return c.resumeAs(ctx, conversation, cwd, why, claudehost.OpenRequest{})
}

// claudeTranscriptExists reads the filesystem itself rather than the
// transcript index, whose folder listings can lag a rename.
func claudeTranscriptExists(root, conversation string) bool {
	projects, err := os.ReadDir(filepath.Join(root, "projects"))
	if err != nil {
		return false
	}
	for _, project := range projects {
		if !project.IsDir() {
			continue
		}
		if info, err := os.Stat(filepath.Join(root, "projects", project.Name(), conversation+".jsonl")); err == nil && info.Mode().IsRegular() {
			return true
		}
	}
	return false
}

// resumeAs is resume with the model, permission mode and name of options,
// for a conversation the host has no settings for yet.
func (c *Claude) resumeAs(ctx context.Context, conversation, cwd, why string, options claudehost.OpenRequest) (*surface.Session, error) {
	root, err := c.conversationRoot(ctx, conversation)
	if err != nil {
		return nil, err
	}
	if root == "" {
		roots, err := surface.ClaudeConfigRoots(c.home)
		if err != nil {
			return nil, err
		}
		found := map[string]bool{}
		for _, candidate := range roots {
			found[candidate] = claudeTranscriptExists(candidate, conversation)
		}
		if root, err = claudeHoldingRoot(conversation, roots, found, nil); err != nil {
			return nil, err
		}
	}
	// Claude finds no conversation to resume without its transcript, which a
	// move to another host takes away, so none is started.
	if root == "" || !claudeTranscriptExists(root, conversation) {
		return nil, surface.DeliveryTerminal(fmt.Errorf("Claude conversation %s has no transcript on this machine to resume", conversation), surface.DeliveryTargetMissing)
	}
	// Claude restores a resumed conversation's title but names the resumed
	// process anew, so the title is passed back as its name.
	if options.Name == "" {
		options.Name = c.conversationTitle(ctx, conversation, root)
	}
	if unreadable := c.unreadableRecords(); len(unreadable) > 0 {
		return nil, refuseUnknownHolders(conversation, unreadable)
	}
	opened, err := c.hostOpen(ctx, claudehost.OpenRequest{Resume: conversation, Cwd: cwd, ConfigDir: root, Name: options.Name, Model: options.Model, PermissionMode: options.PermissionMode, Preface: options.Preface})
	if err != nil {
		return nil, claudeHostResumeError(conversation, err)
	}
	deadline := time.NewTimer(claudeResumeListTimeout)
	defer deadline.Stop()
	ticker := time.NewTicker(100 * time.Millisecond)
	defer ticker.Stop()
	for {
		c.host.forget()
		process, _, err := c.conversationProcess(ctx, conversation, claudePin{pid: opened.PID})
		if err == nil && process != nil && process.PID == opened.PID && claudeHosted(process) {
			log.Printf("Claude host: resumed conversation %s as process %d for %s: %s", conversation, opened.PID, surface.ResumeCause(ctx), why)
			return process, nil
		}
		select {
		case <-ctx.Done():
			return nil, surface.DeliveryOutcomeUnknown(fmt.Errorf("Claude conversation %s opened in the host as process %d but was not listed: %w", conversation, opened.PID, ctx.Err()))
		case <-deadline.C:
			return nil, surface.DeliveryOutcomeUnknown(fmt.Errorf("Claude conversation %s opened in the host as process %d but was not listed", conversation, opened.PID))
		case <-ticker.C:
		}
	}
}

// claudeHostResumeError says why the host did not open a conversation. A
// Claude that exited with an error before it started refused it, which only a
// person can fix; a Claude that could not be started or did not start in time
// is unavailable and retried.
func claudeHostResumeError(conversation string, err error) error {
	switch {
	case claudehost.IsCode(err, "refused"):
		return surface.DeliveryRefused(fmt.Errorf("Claude refused to resume %s: %s", conversation, err))
	case claudehost.IsCode(err, "open_failed"):
		return surface.DeliveryUnavailable(fmt.Errorf("Claude did not resume %s: %s", conversation, err))
	}
	return claudeHostDeliveryError(err)
}

// adoptClaudeProcess attaches process to sess, keeping the Remote Control
// transport a session was addressed through while the process still offers it,
// so a send stays correlated with its transcript turn.
func adoptClaudeProcess(sess, process *surface.Session) {
	if sess.Transport != "" || process.Bridge == "" {
		sess.Transport = process.Transport
	}
	sess.RuntimeKind = process.RuntimeKind
	sess.Bridge = process.Bridge
	sess.PID, sess.PIDIdentity = process.PID, process.PIDIdentity
	sess.Status = process.Status
	sess.Cwd = process.Cwd
	sess.Transcript = process.Transcript
	sess.HasLocal = process.HasLocal
	sess.StartedAt = process.StartedAt
	sess.LastActive = process.LastActive
	if process.Name != "" {
		sess.Name = process.Name
	}
}

// lockConversation serializes resumes of one conversation across Agenthail
// processes, so two senders cannot both find it without a process and start
// two.
func (c *Claude) lockConversation(ctx context.Context, conversation string) (func(), error) {
	return c.lockConversationUnless(ctx, conversation, func() error { return nil })
}

func (c *Claude) conversationLockDir() string {
	return filepath.Join(c.home, ".agenthail", "claude-resume")
}

func (c *Claude) moveHoldMarker(conversation string) string {
	return filepath.Join(c.conversationLockDir(), conversation+".moving")
}

// lockToDeliver is lockConversation for a send, which does not wait out a
// move: the move holds the lock until the conversation has left this host.
func (c *Claude) lockToDeliver(ctx context.Context, conversation string) (func(), error) {
	return c.lockConversationUnless(ctx, conversation, func() error {
		if _, err := os.Stat(c.moveHoldMarker(conversation)); err == nil {
			return surface.DeliveryUnavailable(fmt.Errorf("%w: Claude conversation %s is moving", surface.ErrDeliveryHeld, conversation))
		}
		return nil
	})
}

// holdForMove takes the conversation lock for a move and marks it as held
// for one, so a send gives up instead of waiting for the lock.
func (c *Claude) holdForMove(ctx context.Context, conversation string) (func(), error) {
	unlock, err := c.lockConversation(ctx, conversation)
	if err != nil {
		return nil, err
	}
	marker := c.moveHoldMarker(conversation)
	if err := os.WriteFile(marker, nil, 0600); err != nil {
		unlock()
		return nil, err
	}
	return func() {
		_ = os.Remove(marker)
		unlock()
	}, nil
}

// movedAway reports whether a move took the conversation's transcript to
// another host: it is archived here and no root holds it.
func (c *Claude) movedAway(conversation string) bool {
	roots, err := surface.ClaudeConfigRoots(c.home)
	if err != nil {
		return false
	}
	archived := false
	for _, root := range roots {
		if claudeTranscriptExists(root, conversation) {
			return false
		}
		if info, err := os.Stat(filepath.Join(root, surface.MovedDir, conversation)); err == nil && info.IsDir() {
			archived = true
		}
	}
	return archived
}

func (c *Claude) lockConversationUnless(ctx context.Context, conversation string, busy func() error) (func(), error) {
	dir := c.conversationLockDir()
	if err := os.MkdirAll(dir, 0700); err != nil {
		return nil, err
	}
	file, err := os.OpenFile(filepath.Join(dir, conversation+".lock"), os.O_CREATE|os.O_RDWR, 0600)
	if err != nil {
		return nil, err
	}
	for {
		if err := syscall.Flock(int(file.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); err == nil {
			return func() {
				_ = syscall.Flock(int(file.Fd()), syscall.LOCK_UN)
				_ = file.Close()
			}, nil
		}
		if err := busy(); err != nil {
			_ = file.Close()
			return nil, err
		}
		select {
		case <-ctx.Done():
			_ = file.Close()
			return nil, fmt.Errorf("wait for Claude conversation %s: %w", conversation, ctx.Err())
		case <-time.After(50 * time.Millisecond):
		}
	}
}

// atRest reports whether a session whose process exited belongs to a
// conversation no other process holds, so a message would resume it.
func (c *Claude) atRest(ctx context.Context, sess *surface.Session) bool {
	state, err := c.conversation(ctx, sess.ID, claudePin{})
	return err == nil && !state.alive
}

func claudeTranscriptCwd(path string) string {
	cwd := ""
	_ = transcript.FindJSONL(path, func(line []byte) (bool, error) {
		var record struct {
			Cwd string `json:"cwd"`
		}
		if json.Unmarshal(line, &record) == nil && record.Cwd != "" {
			cwd = record.Cwd
			return true, nil
		}
		return false, nil
	})
	return cwd
}

// conversationTitle is the last title in the conversation's transcript under
// root, the name a person gave it when it started or renamed it.
func (c *Claude) conversationTitle(ctx context.Context, conversation, root string) string {
	roots, err := surface.ClaudeConfigRoots(c.home)
	if err != nil {
		return ""
	}
	for _, path := range c.transcripts.pass(roots)(conversation) {
		if root == "" || claudeTranscriptRoot(path) == root {
			return claudeTranscriptTitle(ctx, path)
		}
	}
	return ""
}

func claudeTranscriptTitle(ctx context.Context, path string) string {
	title := ""
	_ = transcript.FindJSONL(path, func(line []byte) (bool, error) {
		if ctx.Err() != nil {
			return true, nil
		}
		if bytes.Contains(line, []byte(`"custom-title"`)) {
			var record struct {
				Type        string `json:"type"`
				CustomTitle string `json:"customTitle"`
			}
			if json.Unmarshal(line, &record) == nil && record.Type == "custom-title" && strings.TrimSpace(record.CustomTitle) != "" {
				title = record.CustomTitle
			}
		}
		return false, nil
	})
	return title
}
