package daemon

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"math"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/zm2231/agenthail/internal/github"
	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
)

type mcpUntilInput struct {
	Kind   string `json:"kind" jsonschema:"pr (merged or closed), release (next one published), task (settled) or turn (a session's next turn ends)."`
	Target string `json:"target,omitempty" jsonschema:"pr: number or URL. release: owner/name, default your repo. task: taskId. turn: @alias or id."`
	Repo   string `json:"repo,omitempty" jsonschema:"pr: owner/name, outside your repo."`
	After  string `json:"after,omitempty" jsonschema:"release: the tag you have; default the latest now."`
	Hours  int    `json:"hours,omitempty" jsonschema:"Give up after: 1 to 168, default 24."`
}

const (
	waitEventDefaultHours = 24
	waitEventMostHours    = 7 * 24
	// waitEventMissLimit is how many sweeps in a row may read a pull request's repository without it before the wait ends.
	waitEventMissLimit = registry.PRReadFailureLimit
)

func (d *Daemon) waitEventFor(ctx context.Context, caller *mcpCaller, until mcpUntilInput, now time.Time) (*registry.WaitEvent, error) {
	hours := until.Hours
	if hours == 0 {
		hours = waitEventDefaultHours
	}
	if hours < 1 || hours > waitEventMostHours {
		return nil, refuse("invalid", fmt.Sprintf("until.hours is 1 to %d.", waitEventMostHours))
	}
	target := strings.TrimSpace(until.Target)
	if until.Repo != "" && until.Kind != registry.WaitEventPR {
		return nil, refuse("invalid", "until.repo names the repository of a pull request; only kind pr takes it.")
	}
	if until.After != "" && until.Kind != registry.WaitEventRelease {
		return nil, refuse("invalid", "until.after is the release tag you have now; only kind release takes it.")
	}
	var event *registry.WaitEvent
	var err error
	switch until.Kind {
	case registry.WaitEventPR:
		event, err = d.prWaitEvent(ctx, caller, target, strings.TrimSpace(until.Repo))
	case registry.WaitEventRelease:
		event, err = d.releaseWaitEvent(ctx, caller, target, strings.TrimSpace(until.After))
	case registry.WaitEventTask:
		event, err = d.taskWaitEvent(caller, target)
	case registry.WaitEventTurn:
		event, err = d.turnWaitEvent(ctx, caller, target)
	default:
		return nil, refuse("invalid", "until.kind is pr, release, task or turn.")
	}
	if err != nil {
		return nil, mcpRefusalFor(err)
	}
	event.Deadline = now.Add(time.Duration(hours) * time.Hour).UTC()
	return event, nil
}

func (d *Daemon) prWaitEvent(ctx context.Context, caller *mcpCaller, target, repo string) (*registry.WaitEvent, error) {
	ref, err := d.resolvePRRef(ctx, &caller.session, target, repo)
	if err != nil {
		return nil, err
	}
	pr, err := d.github.PullRequest(ctx, ref)
	if err != nil {
		failure := mcpRefusalFor(githubFailure(ref, err))
		failure.Message += ". A wait GitHub cannot read is never told; try again, or use waitingOn."
		return nil, failure
	}
	switch pr.State {
	case "merged":
		return nil, refuse("invalid", fmt.Sprintf("Pull request #%d (%s) is already merged: nothing to wait for, so carry on.", ref.Number, pr.Title))
	case "closed":
		return nil, refuse("invalid", fmt.Sprintf("Pull request #%d (%s) is already closed without merging: nothing to wait for.", ref.Number, pr.Title))
	}
	return &registry.WaitEvent{Kind: registry.WaitEventPR, Label: fmt.Sprintf("PR #%d", ref.Number), Repo: ref.Repo.String(), Number: ref.Number, URL: pr.URL, Title: pr.Title}, nil
}

func (d *Daemon) releaseWaitEvent(ctx context.Context, caller *mcpCaller, target, after string) (*registry.WaitEvent, error) {
	var repo github.Repo
	if target == "" {
		found, err := d.sessionRepo(ctx, &caller.session)
		if err != nil {
			return nil, err
		}
		repo = found
	} else if parsed, ok := github.ParseRepo(target); ok {
		repo = parsed
	} else {
		return nil, refuse("invalid", "until.target for a release is owner/name or host/owner/name.")
	}
	watch, err := d.github.Watch(ctx, repo.Host, nil, []github.Repo{repo})
	if err != nil {
		return nil, refuse("refused", fmt.Sprintf("Cannot read the releases of %s/%s: %s. A wait GitHub cannot read is never told; try again, or use waitingOn.", repo.Owner, repo.Name, err))
	}
	latest, read := watch.Releases[repo]
	if !read {
		return nil, refuse("not_found", fmt.Sprintf("%s/%s was not found, or gh's sign-in cannot see it.", repo.Owner, repo.Name))
	}
	if after != "" && latest.Tag != after {
		return nil, refuse("invalid", fmt.Sprintf("The latest release of %s/%s is already %s, not %s: nothing to wait for.", repo.Owner, repo.Name, releaseTag(latest.Tag), after))
	}
	return &registry.WaitEvent{Kind: registry.WaitEventRelease, Label: "the next " + repo.Name + " release", Repo: repo.String(), Tag: latest.Tag}, nil
}

func releaseTag(tag string) string {
	if tag == "" {
		return "none"
	}
	return tag
}

func (d *Daemon) taskWaitEvent(caller *mcpCaller, target string) (*registry.WaitEvent, error) {
	id, err := strconv.ParseInt(strings.TrimPrefix(target, "#"), 10, 64)
	if err != nil || id < 1 {
		return nil, refuse("invalid", "until.target for a task is its taskId.")
	}
	task, err := d.mcpReadableTask(caller, mcpResultInput{TaskID: id})
	if err != nil {
		return nil, err
	}
	if task.State != registry.TaskRunning {
		return nil, refuse("invalid", fmt.Sprintf("Task %d is already %s: read it with agenthail_result {taskId: %d}.", id, task.State, id))
	}
	return &registry.WaitEvent{Kind: registry.WaitEventTask, Label: fmt.Sprintf("task %d", id), Task: id, Session: task.Child}, nil
}

func (d *Daemon) turnWaitEvent(ctx context.Context, caller *mcpCaller, target string) (*registry.WaitEvent, error) {
	if target == "" {
		return nil, refuse("invalid", "until.target for a turn is the session's @alias or id.")
	}
	session, remote, err := d.mcpTargets(caller).Resolve(ctx, target)
	if err != nil {
		return nil, err
	}
	if remote != nil {
		return nil, refuse("invalid", fmt.Sprintf("%s runs on another computer, and a wait on a turn reads only sessions on this one: start it as a task and wait on that, or use waitingOn.", target))
	}
	if session.ID == caller.session.ID {
		return nil, refuse("invalid", "until.target names you: name the session whose turn you wait on.")
	}
	runtime, _, err := d.Registry.RuntimeState(session.ID)
	if err != nil {
		return nil, err
	}
	return &registry.WaitEvent{Kind: registry.WaitEventTurn, Label: d.answerTarget(session.ID) + "'s turn", Session: session.ID, CompletedTurn: runtime.CompletedTurnID}, nil
}

// armEventWait has the existing task notice wake a parent that waits on its own task, so it is not told twice.
func (d *Daemon) armEventWait(caller *mcpCaller, event *registry.WaitEvent) error {
	if event == nil || event.Kind != registry.WaitEventTask {
		return nil
	}
	task, found, err := d.Registry.TaskByID(event.Task)
	if err != nil || !found || task.Parent != caller.session.ID {
		return err
	}
	return d.Registry.ArmTaskWake(task.ID)
}

// eventWaitMisses counts, per wait, the sweeps in a row whose read of a pull request's host did not return it.
type eventWaitMisses struct {
	mu     sync.Mutex
	counts map[string]int
}

func (m *eventWaitMisses) miss(key string) int {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.counts == nil {
		m.counts = map[string]int{}
	}
	m.counts[key]++
	return m.counts[key]
}

func (m *eventWaitMisses) seen(key string) {
	m.mu.Lock()
	defer m.mu.Unlock()
	delete(m.counts, key)
}

func eventWaitKey(end registry.TurnEnd) string {
	return fmt.Sprintf("event-wait:%s:%d", end.SessionID, end.StartedAt.UnixMilli())
}

func (d *Daemon) localEventWaits() ([]registry.TurnEnd, error) {
	waits, err := d.Registry.EventWaits()
	if err != nil {
		return nil, err
	}
	local := waits[:0]
	for _, end := range waits {
		if _, _, remote := hosts.Split(end.SessionID); !remote && end.Event != nil {
			local = append(local, end)
		}
	}
	return local, nil
}

func (h prHost) EventWaits() ([]github.Ref, []github.Repo, error) {
	waits, err := h.d.localEventWaits()
	if err != nil {
		return nil, nil, err
	}
	var refs []github.Ref
	var releases []github.Repo
	for _, end := range waits {
		repo, ok := github.ParseRepo(end.Event.Repo)
		if !ok {
			continue
		}
		switch end.Event.Kind {
		case registry.WaitEventPR:
			refs = append(refs, github.Ref{Repo: repo, Number: end.Event.Number})
		case registry.WaitEventRelease:
			releases = append(releases, repo)
		}
	}
	return refs, releases, nil
}

func (h prHost) EventsRead(host string, watch github.Watch, now time.Time) {
	h.d.eventsRead(host, watch, now)
}

func (d *Daemon) eventsRead(host string, watch github.Watch, now time.Time) {
	waits, err := d.localEventWaits()
	if err != nil {
		d.log.Printf("event waits: %s", err)
		return
	}
	for _, end := range waits {
		repo, ok := github.ParseRepo(end.Event.Repo)
		if !ok || repo.Host != host {
			continue
		}
		event := end.Event
		switch event.Kind {
		case registry.WaitEventPR:
			key := eventWaitKey(end)
			status, found := watch.Statuses[github.Ref{Repo: repo, Number: event.Number}]
			if !found {
				if d.eventMisses.miss(key) >= waitEventMissLimit {
					d.fireEventWait(end, fmt.Sprintf("[agenthail] GitHub has not returned pull request #%d on the last %d reads, so the wait on it ended: %s.", event.Number, waitEventMissLimit, event.URL), now)
				}
				continue
			}
			d.eventMisses.seen(key)
			switch status.State {
			case "merged":
				d.fireEventWait(end, fmt.Sprintf("[agenthail] Pull request #%d (%s) was merged: %s. Your last turn waited on it.", event.Number, status.Title, event.URL), now)
			case "closed":
				d.fireEventWait(end, fmt.Sprintf("[agenthail] Pull request #%d (%s) was closed without merging: %s. Your last turn waited on it.", event.Number, status.Title, event.URL), now)
			}
		case registry.WaitEventRelease:
			if latest, read := watch.Releases[repo]; read && latest.Tag != event.Tag {
				d.fireEventWait(end, fmt.Sprintf("[agenthail] %s/%s published release %s: %s. Your last turn waited on it.", repo.Owner, repo.Name, latest.Tag, latest.URL), now)
			}
		}
	}
}

// sweepEventWaits runs every observer pass: it tells waits on a task or another session's turn, and ends any wait past
// its deadline. Pull requests and releases are read by the pull request watcher's sweep (eventsRead).
func (d *Daemon) sweepEventWaits(now time.Time) {
	waits, err := d.localEventWaits()
	if err != nil {
		d.log.Printf("event waits: %s", err)
		return
	}
	for _, end := range waits {
		if message, happened, err := d.eventHappened(end); err != nil {
			d.log.Printf("event wait of %s: %s", d.resolveDisplay(end.SessionID), err)
			continue
		} else if happened {
			d.fireEventWait(end, message, now)
			continue
		}
		if !now.Before(end.Event.Deadline) {
			d.fireEventWait(end, d.eventTimedOut(end), now)
		}
	}
}

// eventHappened reads a wait on a task or turn; an empty message with happened is a task's parent, which the task's
// own notice wakes.
func (d *Daemon) eventHappened(end registry.TurnEnd) (string, bool, error) {
	event := end.Event
	switch event.Kind {
	case registry.WaitEventTask:
		task, found, err := d.Registry.TaskByID(event.Task)
		if err != nil {
			return "", false, err
		}
		if !found {
			return fmt.Sprintf("[agenthail] Task %d is gone, so the wait on it ended.", event.Task), true, nil
		}
		if task.State == registry.TaskRunning {
			return "", false, nil
		}
		if task.Parent == end.SessionID {
			return "", true, nil
		}
		return fmt.Sprintf("[agenthail] Task %d (%s) is %s. Read it with agenthail_result {taskId: %d}. Your last turn waited on it.", task.ID, d.answerTarget(task.Child), task.State, task.ID), true, nil
	case registry.WaitEventTurn:
		name := d.answerTarget(event.Session)
		archived, err := d.Registry.SessionArchived(event.Session)
		if errors.Is(err, sql.ErrNoRows) || err == nil && archived {
			return fmt.Sprintf("[agenthail] %s was archived, so the wait on its turn ended.", name), true, nil
		}
		if err != nil {
			return "", false, err
		}
		runtime, _, err := d.Registry.RuntimeState(event.Session)
		if err != nil || runtime.CompletedTurnID == "" || runtime.CompletedTurnID == event.CompletedTurn {
			return "", false, err
		}
		said := ""
		if turn, found, err := d.Registry.CompletedTurnEnd(event.Session, runtime.CompletedTurnID); err == nil && found && turn.Headline != "" {
			said = fmt.Sprintf(": %q", shownLine(turn.Headline, headlineShownRunes))
		}
		return fmt.Sprintf("[agenthail] %s ended a turn%s. Read it with agenthail_read {sessionId: %q}. Your last turn waited on it.", name, said, name), true, nil
	}
	return "", false, nil
}

func (d *Daemon) eventTimedOut(end registry.TurnEnd) string {
	event := end.Event
	hours := int(math.Round(event.Deadline.Sub(end.EndedAt).Hours()))
	var what string
	switch event.Kind {
	case registry.WaitEventPR:
		what = fmt.Sprintf("Pull request #%d has not merged or closed", event.Number)
	case registry.WaitEventRelease:
		repo, _ := github.ParseRepo(event.Repo)
		what = fmt.Sprintf("%s/%s has published no new release", repo.Owner, repo.Name)
	case registry.WaitEventTask:
		what = fmt.Sprintf("Task %d has not settled", event.Task)
	case registry.WaitEventTurn:
		what = d.answerTarget(event.Session) + " has not ended a turn"
	}
	message := fmt.Sprintf("[agenthail] %s in %s, so the wait on it ended", what, hoursText(hours))
	if repo, ok := github.ParseRepo(event.Repo); ok {
		if problem := d.prs.HostProblem(repo.Host); problem != "" {
			message += "; GitHub could not be read: " + problem
		}
	}
	return message + ". Wait again with until, or put it to someone with waitingOn."
}

func hoursText(hours int) string {
	if hours == 1 {
		return "1 hour"
	}
	return fmt.Sprintf("%d hours", hours)
}

// fireEventWait claims the wait's one wake before sending it, so the pull request sweep and the observer never both send.
func (d *Daemon) fireEventWait(end registry.TurnEnd, message string, now time.Time) {
	fired, err := d.Registry.FireEventWait(end.SessionID, end.StartedAt, now)
	if err != nil || !fired {
		if err != nil {
			d.log.Printf("end the event wait of %s: %s", d.resolveDisplay(end.SessionID), err)
		}
		return
	}
	d.eventMisses.seen(eventWaitKey(end))
	if message == "" {
		return
	}
	if _, err := d.sendNotice(noticeRecipient{sessionID: end.SessionID, role: "waiter"}, message, eventWaitKey(end)); err != nil {
		d.log.Printf("wake %s on its event: %s", d.resolveDisplay(end.SessionID), err)
	}
}
