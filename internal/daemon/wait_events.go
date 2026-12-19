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
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/targets"
)

type mcpUntilInput struct {
	Kind   string      `json:"kind" jsonschema:"time (sleep until then), pr (merged or closed), release (next one published), task (settled), turn (another session's next turn ends; never your lead's) or condition (signaled by name)."`
	Target string      `json:"target,omitempty" jsonschema:"pr: number or URL. release: owner/name, default your repo. task: taskId. turn: @alias or id. condition: its name."`
	Repo   string      `json:"repo,omitempty" jsonschema:"pr: owner/name, outside your repo."`
	At     string      `json:"at,omitempty" jsonschema:"time: when, with its zone offset, such as 2026-12-14T18:47:00-06:00."`
	After  minutesText `json:"after,omitempty" jsonschema:"time: minutes from now, instead of at. release: the tag you have; default the latest now."`
	Hours  int         `json:"hours,omitempty" jsonschema:"Give up after: 1 to 168, default 24. Not for time."`
}

const (
	waitEventDefaultHours = 24
	waitEventMostHours    = 7 * 24
	// waitEventMissLimit is how many sweeps in a row may read a pull request's repository without it before the wait ends.
	waitEventMissLimit = registry.PRReadFailureLimit
)

func (d *Daemon) waitEventFor(ctx context.Context, caller *mcpCaller, until mcpUntilInput, now time.Time) (*registry.WaitEvent, error) {
	return d.untilEvent(until, now, func(kind, target string) (*registry.WaitEvent, error) {
		switch kind {
		case registry.WaitEventTask:
			return d.taskWaitEvent(caller, target)
		case registry.WaitEventTurn:
			return d.turnWaitEvent(ctx, caller, target)
		}
		return d.sharedWaitEvent(ctx, &caller.session, until, target)
	})
}

// untilEvent checks what every wait on an event takes, reads the event with read, and sets its deadline.
func (d *Daemon) untilEvent(until mcpUntilInput, now time.Time, read func(kind, target string) (*registry.WaitEvent, error)) (*registry.WaitEvent, error) {
	if until.Kind == registry.WaitEventTime {
		return sleepEvent(until, now)
	}
	if strings.TrimSpace(until.At) != "" {
		return nil, refuse("invalid", "until.at is when a wait on a time ends; only kind time takes it.")
	}
	hours := until.Hours
	if hours == 0 {
		hours = waitEventDefaultHours
	}
	if hours < 1 || hours > waitEventMostHours {
		return nil, refuse("invalid", fmt.Sprintf("until.hours is 1 to %d.", waitEventMostHours))
	}
	if until.Repo != "" && until.Kind != registry.WaitEventPR {
		return nil, refuse("invalid", "until.repo names the repository of a pull request; only kind pr takes it.")
	}
	if until.After != "" && until.Kind != registry.WaitEventRelease {
		return nil, refuse("invalid", "until.after is the release tag you have now; only kind release takes it.")
	}
	switch until.Kind {
	case registry.WaitEventPR, registry.WaitEventRelease, registry.WaitEventTask, registry.WaitEventTurn, registry.WaitEventCondition:
	default:
		return nil, refuse("invalid", "until.kind is time, pr, release, task, turn or condition.")
	}
	event, err := read(until.Kind, strings.TrimSpace(until.Target))
	if err != nil {
		return nil, mcpRefusalFor(err)
	}
	event.Deadline = now.Add(time.Duration(hours) * time.Hour).UTC()
	return event, nil
}

func sleepEvent(until mcpUntilInput, now time.Time) (*registry.WaitEvent, error) {
	switch {
	case until.Hours != 0:
		return nil, refuse("invalid", "until.hours is how long to wait on an event; a wait on a time ends at its time, so give at or after alone.")
	case strings.TrimSpace(until.Target) != "" || strings.TrimSpace(until.Repo) != "":
		return nil, refuse("invalid", "A wait on a time takes at or after, not target or repo.")
	}
	at, err := scheduledTime(until.At, string(until.After), now)
	if err != nil {
		return nil, err
	}
	return &registry.WaitEvent{Kind: registry.WaitEventTime, Label: "until " + dueText(at), At: at, Deadline: at}, nil
}

// sharedWaitEvent reads an event that reads the same from any session of the project: a pull request, a release or
// a condition.
func (d *Daemon) sharedWaitEvent(ctx context.Context, session *surface.Session, until mcpUntilInput, target string) (*registry.WaitEvent, error) {
	switch until.Kind {
	case registry.WaitEventPR:
		return d.prWaitEvent(ctx, session, target, strings.TrimSpace(until.Repo))
	case registry.WaitEventRelease:
		return d.releaseWaitEvent(ctx, session, target, strings.TrimSpace(string(until.After)))
	case registry.WaitEventCondition:
		return d.conditionWaitEvent(*session, target)
	}
	return nil, refuse("invalid", "until.kind "+until.Kind+" is not one a snooze takes: use pr, release, task or condition, or minutes for a time.")
}

func (d *Daemon) conditionWaitEvent(session surface.Session, target string) (*registry.WaitEvent, error) {
	name := registry.NormalCondition(target)
	if name == "" {
		return nil, refuse("invalid", `until.target for a condition is its name, such as "forge free".`)
	}
	project, err := d.sessionProject(session)
	if err != nil {
		return nil, err
	}
	if project == nil {
		return nil, refuse("invalid", "A condition is signaled within a project, and this session is in none.")
	}
	signal, _, err := d.Registry.Condition(project.ID, name)
	if err != nil {
		return nil, err
	}
	return &registry.WaitEvent{Kind: registry.WaitEventCondition, Label: strconv.Quote(name), Condition: name, Project: project.ID, Signaled: signal.At}, nil
}

func (d *Daemon) prWaitEvent(ctx context.Context, session *surface.Session, target, repo string) (*registry.WaitEvent, error) {
	ref, err := d.resolvePRRef(ctx, session, target, repo)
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

func (d *Daemon) releaseWaitEvent(ctx context.Context, session *surface.Session, target, after string) (*registry.WaitEvent, error) {
	var repo github.Repo
	if target == "" {
		found, err := d.sessionRepo(ctx, session)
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
	if refusal := d.waitOnOwnHearer(caller, session, remote, target); refusal != nil {
		return nil, refusal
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

func (d *Daemon) waitOnOwnHearer(caller *mcpCaller, session *surface.Session, remote *targets.Remote, target string) *mcpRefusal {
	id := ""
	switch {
	case remote != nil:
		id = remote.ID
	case session != nil:
		id = session.ID
	}
	leads, err := d.loadLeadDirectory()
	if err != nil || id == "" {
		return nil
	}
	for _, hearer := range leads.hearersOf(caller.session.ID, caller.project) {
		if bareSessionID(hearer.sessionID) != bareSessionID(id) {
			continue
		}
		return refuse("invalid", fmt.Sprintf("%s is your %s: its messages already wake you, and a wait on its turn would wake you at each of its turns. To hold, end with nothing, or until {kind: \"time\"}.", target, hearer.role))
	}
	return nil
}

func bareSessionID(id string) string {
	_, raw, _ := hosts.Split(id)
	return raw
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
	snoozes, err := h.d.Registry.SnoozedTurnWaits()
	if err != nil {
		return nil, nil, err
	}
	events := make([]*registry.WaitEvent, 0, len(waits)+len(snoozes))
	for _, end := range waits {
		events = append(events, end.Event)
	}
	for _, snooze := range snoozes {
		events = append(events, snooze.SnoozeEvent)
	}
	var refs []github.Ref
	var releases []github.Repo
	for _, event := range events {
		repo, ok := github.ParseRepo(event.Repo)
		if !ok {
			continue
		}
		switch event.Kind {
		case registry.WaitEventPR:
			refs = append(refs, github.Ref{Repo: repo, Number: event.Number})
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
	d.endSnoozesRead(host, watch, now)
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
					d.fireEventWait(end, fmt.Sprintf("[agenthail] GitHub has not returned pull request #%d on the last %d reads, so the wait on it ended.\n%s", event.Number, waitEventMissLimit, event.URL), now)
				}
				continue
			}
			d.eventMisses.seen(key)
			switch status.State {
			case "merged":
				d.fireEventWait(end, fmt.Sprintf("[agenthail] Pull request #%d (%s) was merged. Your last turn waited on it.\n%s", event.Number, status.Title, event.URL), now)
			case "closed":
				d.fireEventWait(end, fmt.Sprintf("[agenthail] Pull request #%d (%s) was closed without merging. Your last turn waited on it.\n%s", event.Number, status.Title, event.URL), now)
			}
		case registry.WaitEventRelease:
			if latest, read := watch.Releases[repo]; read && latest.Tag != event.Tag {
				d.fireEventWait(end, fmt.Sprintf("[agenthail] %s/%s published release %s. Your last turn waited on it.\n%s", repo.Owner, repo.Name, latest.Tag, latest.URL), now)
			}
		}
	}
}

// endSnoozesRead ends the snoozes of waits held until a pull request merged or closed, or a release was published; a
// pull request GitHub stops returning holds the snooze until its deadline.
func (d *Daemon) endSnoozesRead(host string, watch github.Watch, now time.Time) {
	snoozes, err := d.Registry.SnoozedTurnWaits()
	if err != nil {
		d.log.Printf("snoozed waits: %s", err)
		return
	}
	for _, snooze := range snoozes {
		event := snooze.SnoozeEvent
		repo, ok := github.ParseRepo(event.Repo)
		if !ok || repo.Host != host {
			continue
		}
		happened := false
		switch event.Kind {
		case registry.WaitEventPR:
			status, found := watch.Statuses[github.Ref{Repo: repo, Number: event.Number}]
			happened = found && (status.State == "merged" || status.State == "closed")
		case registry.WaitEventRelease:
			latest, read := watch.Releases[repo]
			happened = read && latest.Tag != event.Tag
		}
		if !happened {
			continue
		}
		if _, err := d.Registry.EndTurnWaitSnooze(snooze.SessionID, snooze.Origin, snooze.SnoozedAt, now); err != nil {
			d.log.Printf("snoozed waits: end the snooze of %s: %s", d.resolveDisplay(snooze.SessionID), err)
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
		if end.Event.Kind == registry.WaitEventTime {
			if !now.Before(end.Event.At) {
				d.fireEventWait(end, sleepOverMessage(end, now), now)
			}
			continue
		}
		if message, happened, err := d.eventHappened(end.SessionID, end.Event); err != nil {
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

// eventHappened reads a wait of sessionID on a task, a turn or a condition; a hearer's snooze names no session. A
// parent waiting on its own task is woken by the task's notice when that is armed: the wait ends silently once the
// notice is queued, and holds until then.
func (d *Daemon) eventHappened(sessionID string, event *registry.WaitEvent) (string, bool, error) {
	switch event.Kind {
	case registry.WaitEventTask:
		task, found, err := d.Registry.TaskByID(event.Task)
		if err != nil {
			return "", false, err
		}
		if !found {
			return fmt.Sprintf("[agenthail] The task your last turn waited on is gone, so the wait on it ended.\nIt was task %d.", event.Task), true, nil
		}
		if task.State == registry.TaskRunning {
			return "", false, nil
		}
		if sessionID != "" && task.Parent == sessionID {
			notified, err := d.Registry.DeliveryKeyUsed(taskWakeKey(task.ID))
			if err != nil || notified {
				return "", notified, err
			}
			if task.Wake {
				return "", false, nil
			}
		}
		return fmt.Sprintf("[agenthail] %s's task is %s. Your last turn waited on it.\nIt is task %d. Read it with agenthail_result {taskId: %d}; its session is %s.", d.resolveDisplay(task.Child), task.State, task.ID, task.ID, d.answerTarget(task.Child)), true, nil
	case registry.WaitEventTurn:
		name, target := d.resolveDisplay(event.Session), d.answerTarget(event.Session)
		archived, err := d.Registry.SessionArchived(event.Session)
		if errors.Is(err, sql.ErrNoRows) || err == nil && archived {
			return fmt.Sprintf("[agenthail] %s was archived, so the wait on its turn ended.\nIts session is %s.", name, target), true, nil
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
		return fmt.Sprintf("[agenthail] %s ended a turn%s. Your last turn waited on it.\nRead it with agenthail_read {sessionId: %q}.", name, said, target), true, nil
	case registry.WaitEventCondition:
		signal, found, err := d.Registry.Condition(event.Project, event.Condition)
		if err != nil || !found || !signal.At.After(event.Signaled) {
			return "", false, err
		}
		return conditionSignaledMessage(d.resolveDisplay(signal.By), signal), true, nil
	}
	return "", false, nil
}

func sleepOverMessage(end registry.TurnEnd, now time.Time) string {
	message := fmt.Sprintf("[agenthail] It is %s, the time your last turn slept until.%s", dueText(end.Event.At), lateText(end.Event.At, now))
	if end.Headline != "" {
		message += "\nThat turn ended: " + end.Headline
	}
	return message
}

func conditionSignaledMessage(by string, signal registry.ConditionSignal) string {
	message := fmt.Sprintf("[agenthail] %s signaled %q. Your last turn waited on it.", by, signal.Name)
	if signal.Message != "" {
		message += "\n" + signal.Message
	}
	return message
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
		what = "The task your last turn waited on has not settled"
	case registry.WaitEventTurn:
		what = d.resolveDisplay(event.Session) + " has not ended a turn"
	case registry.WaitEventCondition:
		what = fmt.Sprintf("No one signaled %q", event.Condition)
	}
	message := fmt.Sprintf("[agenthail] %s in %s, so the wait on it ended", what, hoursText(hours))
	problem := ""
	if repo, ok := github.ParseRepo(event.Repo); ok {
		problem = d.prs.HostProblem(repo.Host)
	}
	if problem != "" {
		message += "; GitHub could not be read.\n" + problem
	}
	message += "."
	switch event.Kind {
	case registry.WaitEventTask:
		message += fmt.Sprintf("\nIt is task %d.", event.Task)
	case registry.WaitEventTurn:
		message += "\nIts session is " + d.answerTarget(event.Session) + "."
	}
	return message + "\nWait again with until, or put it to someone with waitingOn."
}

func hoursText(hours int) string {
	if hours == 1 {
		return "1 hour"
	}
	return fmt.Sprintf("%d hours", hours)
}

func (d *Daemon) fireEventWait(end registry.TurnEnd, message string, now time.Time) {
	fired, err := d.Registry.FireEventWait(end.SessionID, end.StartedAt, now, message, eventWaitKey(end))
	if err != nil {
		d.log.Printf("wake %s on its event: %s", d.resolveDisplay(end.SessionID), err)
		return
	}
	if fired {
		d.eventMisses.seen(eventWaitKey(end))
	}
}
