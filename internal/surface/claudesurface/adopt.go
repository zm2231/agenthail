package claudesurface

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"syscall"
	"time"

	"github.com/zm2231/agenthail/internal/claudehost"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/transcript"
)

const claudeAdoptPollEvery = 500 * time.Millisecond

var claudeAdoptStopTimeout = 20 * time.Second

// claudeAdoptable reports whether sess runs where AdoptSession moves
// sessions from: a terminal or a background job. A host session is already
// in the host. Like the other lifecycle flags it follows the runtime; the
// conversation's own state, such as its transcript, is checked when the
// adoption runs.
func claudeAdoptable(sess *surface.Session) bool {
	return sess != nil && (sess.RuntimeKind == surface.RuntimeClaudeCLI || sess.RuntimeKind == surface.RuntimeClaudeBackground)
}

// AdoptSession reopens a conversation in Agenthail's host. The process that
// holds it is stopped first once it is idle: a host session is closed, a
// background job stopped, and a terminal process only with the person's
// consent. A session the host already holds is returned unchanged.
func (c *Claude) AdoptSession(ctx context.Context, sess *surface.Session, request surface.AdoptRequest) (*surface.AdoptResult, error) {
	conversation := sess.ID
	if conversation == "" || strings.ContainsAny(conversation, `/\`) || strings.HasPrefix(conversation, ".") {
		return nil, surface.DeliveryTerminal(fmt.Errorf("Claude session %q is not a conversation id", sess.ID), surface.DeliveryTargetMissing)
	}
	unlock, err := c.lockConversation(ctx, conversation)
	if err != nil {
		return nil, surface.DeliveryUnavailable(err)
	}
	defer unlock()

	root, err := c.conversationRoot(ctx, conversation)
	if err != nil {
		return nil, err
	}
	if root == "" {
		return nil, surface.DeliveryTerminal(fmt.Errorf("Claude conversation %s has no transcript in any config root", conversation), surface.DeliveryTargetMissing)
	}
	pass := c.readRecords()
	if pass.err != nil {
		return nil, surface.DeliveryUnavailable(pass.err)
	}
	holder, err := c.soleHolder(ctx, conversation, root, pass)
	if err != nil || (holder != nil && holder.hosted) {
		return hostedUnchanged(sess, holder, err)
	}
	if pass, err = c.awaitReadableRecords(ctx, conversation, request.Wait); err != nil {
		return nil, err
	}
	// A holder whose record was torn during the first count reads now.
	holder, err = c.soleHolder(ctx, conversation, root, pass)
	if err != nil || (holder != nil && holder.hosted) {
		return hostedUnchanged(sess, holder, err)
	}
	result := &surface.AdoptResult{}
	if holder != nil {
		if result.Stopped, err = c.quiesce(ctx, conversation, root, holder, request); err != nil {
			return nil, err
		}
	}
	transcripts := c.transcripts.pass([]string{root})(conversation)
	if len(transcripts) != 1 {
		return nil, fmt.Errorf("Claude conversation %s has %d transcripts in %s", conversation, len(transcripts), root)
	}
	cwd := sess.Cwd
	if holder != nil && holder.session.Cwd != "" {
		cwd = holder.session.Cwd
	}
	if cwd == "" {
		cwd = claudeTranscriptCwd(transcripts[0])
	}
	if cwd == "" {
		return nil, surface.DeliveryTerminal(fmt.Errorf("Claude conversation %s has no known working directory to resume in", conversation), surface.DeliveryTargetMissing)
	}
	if result.Session, err = c.resume(ctx, conversation, cwd, "it is adopted into the Claude host"); err != nil {
		return nil, err
	}
	return result, nil
}

func (c *Claude) soleHolder(ctx context.Context, conversation, root string, pass claudeRecordsRead) (*claudeAdoptHolder, error) {
	if holders := holderRecords(pass.records, conversation); len(holders) > 1 {
		return nil, refuseSharedAdoption(conversation, holders)
	}
	return c.adoptHolder(ctx, conversation, root, pass)
}

func hostedUnchanged(sess *surface.Session, holder *claudeAdoptHolder, err error) (*surface.AdoptResult, error) {
	if err != nil {
		return nil, err
	}
	session := *sess
	adoptClaudeProcess(&session, &holder.session)
	return &surface.AdoptResult{Session: &session, Unchanged: true}, nil
}

type claudeAdoptHolder struct {
	// starting is a background job Claude lists that has not written its
	// session record yet.
	starting   bool
	session    surface.Session
	record     map[string]any
	hosted     bool
	background bool
}

// adoptHolder returns the live process pass shows holding a conversation,
// or nil.
func (c *Claude) adoptHolder(ctx context.Context, conversation, root string, pass claudeRecordsRead) (*claudeAdoptHolder, error) {
	transcripts := c.transcripts.pass(pass.roots)
	for _, record := range pass.records {
		if transcript.String(record.fields, "sessionId") != conversation {
			continue
		}
		if pid, _ := record.fields["pid"].(float64); pid <= 0 {
			continue
		}
		holder := &claudeAdoptHolder{record: record.fields, background: transcript.String(record.fields, "kind") == "bg"}
		if process, ok := c.process(ctx, record, transcripts); ok {
			c.enrich(ctx, &process)
			holder.session = process.session
		} else {
			pid, _ := record.fields["pid"].(float64)
			holder.session = surface.Session{ID: conversation, PID: int(pid), Cwd: transcript.String(record.fields, "cwd"), Status: claudePeerStatus(record.fields), Transcript: onlyTranscript(transcripts(conversation))}
			holder.session.BackgroundTasks = c.recordBackground(ctx, &holder.session)
		}
		holder.hosted = claudeHosted(&holder.session)
		return holder, nil
	}
	// A background job that is still starting holds the conversation before
	// it writes its session record; only Claude's job catalog shows it.
	jobs, err := c.backgroundJobs(ctx, root)
	if err != nil {
		return nil, err
	}
	for _, job := range jobs {
		if job.Kind == "background" && job.SessionID == conversation && (job.State == "starting" || claudeProcessAlive(job.PID)) {
			return &claudeAdoptHolder{session: surface.Session{ID: conversation, PID: job.PID, Cwd: job.Cwd}, background: true, starting: true}, nil
		}
	}
	return nil, nil
}

// nextHolder rereads the holder a quiesce waits on. A pass that finds no
// holder while a live process's record cannot be read does not show that the
// holder left, so it is not known.
func (c *Claude) nextHolder(ctx context.Context, conversation, root string) (*claudeAdoptHolder, bool, error) {
	pass := c.readRecords()
	if pass.err != nil {
		return nil, false, pass.err
	}
	holder, err := c.adoptHolder(ctx, conversation, root, pass)
	if err != nil || holder == nil && len(pass.unreadable) > 0 {
		return nil, false, err
	}
	return holder, true, nil
}

// adoptBusy names the work a stop would cut off: a turn, a question or
// permission prompt, or a running background task. A hosted Claude's record
// stays busy after its turn while background work runs, so for one the host
// runs the turn is the host's and the background work its tasks.
func adoptBusy(holder *claudeAdoptHolder) string {
	status := transcript.String(holder.record, "status")
	switch {
	case holder.starting:
		return "its background job is starting"
	case status == "waiting" || holder.record["waitingFor"] != nil || holder.session.WaitingOn != nil:
		return "it is waiting on a question or permission"
	case holder.session.Status == surface.StatusBusy || status == "busy" && !holder.hosted:
		return "a turn is running"
	case surface.BackgroundRunning(holder.session.BackgroundTasks):
		return "a background task is running"
	}
	return ""
}

// holderBusy is adoptBusy, except that a hosted session is judged by its
// host's listing: its record stays busy while background work runs, so only
// the host tells a turn from a background task.
func (c *Claude) holderBusy(ctx context.Context, holder *claudeAdoptHolder) string {
	if !holder.hosted || holder.starting {
		return adoptBusy(holder)
	}
	listed, ok := c.host.session(ctx, holder.session.ID, holder.session.PID)
	switch {
	case !ok:
		return adoptBusy(holder)
	case len(listed.Requests) > 0:
		return "it is waiting on a question or permission"
	case surface.BackgroundRunning(listedBackground(listed)):
		return "a background task is running"
	case listed.State != "idle" || listed.Turn == "running":
		return "a turn is running"
	}
	return ""
}

// quiesce stops the process that holds the conversation once it is idle,
// and waits until no process holds it. A terminal process is only stopped
// with the person's consent.
func (c *Claude) quiesce(ctx context.Context, conversation, root string, holder *claudeAdoptHolder, request surface.AdoptRequest) (string, error) {
	deadline := time.Now().Add(request.Wait)
	for {
		reason := c.holderBusy(ctx, holder)
		if reason == "" && holder.hosted {
			// A turn can start after the check, from a send or from Claude
			// itself, so the host closes the session only if it is still idle.
			err := c.host.client.CloseIdle(ctx, conversation)
			switch {
			case claudehost.IsCode(err, "busy"):
				if reason = c.holderBusy(ctx, holder); reason == "" {
					reason = "a turn is running"
				}
			case err != nil && !claudehost.IsCode(err, "not_open"):
				return "", claudeHostDeliveryError(err)
			}
		}
		if reason == "" {
			break
		}
		if !time.Now().Before(deadline) {
			return "", surface.DeliveryTerminal(&surface.AdoptBusyError{Session: conversation, Reason: reason}, surface.DeliveryInvalidRequest)
		}
		select {
		case <-ctx.Done():
			return "", ctx.Err()
		case <-time.After(claudeAdoptPollEvery):
		}
		next, known, err := c.nextHolder(ctx, conversation, root)
		if err != nil {
			return "", err
		}
		if !known {
			continue
		}
		if next == nil {
			return "", nil
		}
		holder = next
	}
	var stopped string
	switch {
	case holder.hosted:
		stopped = "host"
	case holder.background:
		records, err := c.backgroundJobs(ctx, root)
		if err != nil {
			return "", err
		}
		job, jobRoot := "", root
		for _, record := range records {
			if record.Kind == "background" && record.SessionID == conversation {
				job, jobRoot = record.ID, record.root
			}
		}
		if job == "" {
			return "", fmt.Errorf("Claude conversation %s runs as a background job Claude does not list", conversation)
		}
		if output, err := c.backgroundCommand(ctx, jobRoot, "", "stop", job); err != nil {
			return "", surface.DeliveryOutcomeUnknown(fmt.Errorf("Claude stop %s: %w: %s", job, err, string(output)))
		}
		stopped = "background job " + job
	default:
		if !request.StopTerminal {
			return "", surface.DeliveryTerminal(&surface.AdoptConsentError{Session: conversation, PID: holder.session.PID}, surface.DeliveryInvalidRequest)
		}
		if !claudeRecordLive(holder.record) {
			break
		}
		if err := syscall.Kill(holder.session.PID, syscall.SIGTERM); err != nil && !errors.Is(err, syscall.ESRCH) {
			return "", fmt.Errorf("stop terminal Claude process %d: %w", holder.session.PID, err)
		}
		stopped = fmt.Sprintf("terminal process %d", holder.session.PID)
	}
	stop := time.Now().Add(claudeAdoptStopTimeout)
	for {
		c.host.forget()
		next, known, err := c.nextHolder(ctx, conversation, root)
		if err != nil {
			return "", err
		}
		if known && next == nil {
			return stopped, nil
		}
		if !time.Now().Before(stop) {
			if !known {
				return "", surface.DeliveryOutcomeUnknown(fmt.Errorf("Claude conversation %s was asked to stop (%s) but a live Claude process's session record cannot be read, so it may still hold it", conversation, stopped))
			}
			return "", surface.DeliveryOutcomeUnknown(fmt.Errorf("Claude conversation %s was asked to stop (%s) but process %d still holds it", conversation, stopped, next.session.PID))
		}
		select {
		case <-ctx.Done():
			return "", ctx.Err()
		case <-time.After(claudeAdoptPollEvery / 5):
		}
	}
}
