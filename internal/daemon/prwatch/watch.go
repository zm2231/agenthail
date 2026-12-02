// Package prwatch links sessions to their pull requests and watches them:
// it reads each watched pull request from GitHub, wakes the session when
// something needs it, logs the outcome to the work the session holds, and
// settles the session's worktree once its branch merges.
package prwatch

import (
	"context"
	"errors"
	"fmt"
	"log"
	"slices"
	"sync"
	"time"

	"github.com/zm2231/agenthail/internal/github"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

const (
	prRateFloor      = 100
	BackoffFirst     = 4 * time.Minute
	prBackoffLongest = 30 * time.Minute
	// Unwatched open pull requests ride along in every fifth sweep's request: no extra request, about one point each.
	unwatchedEvery = 5
)

type Store interface {
	WatchedPRs() ([]registry.SessionPR, error)
	UnwatchedOpenPRs() ([]registry.SessionPR, error)
	TaskForChild(childID string) (registry.Task, bool, error)
	WorkForSession(sessionID string) (registry.WorkRecord, bool, error)
	SessionWork() (map[string]registry.WorkRecord, error)
	SessionHasPRIn(sessionID, repo string) (bool, error)
	SessionPR(sessionID, repo string, number int) (registry.SessionPR, bool, error)
}

// Host is what the watcher needs from the daemon that runs it.
type Host interface {
	GitHub() github.Client
	// ChangePRs runs a registry write and republishes the session rows it changed.
	ChangePRs(write func(*registry.Registry) (bool, error)) (bool, error)
	// RowsChanged republishes session rows whose pull request problem changed.
	RowsChanged()
	// BoardsRead rereads open work boards: a read can change which session's copy of a pull request a board shows.
	BoardsRead()
	Display(sessionID string) string
	// LogItem logs a line to the work item the session holds on the ledger
	// keyed ledgerKey, marked as written by the PR watcher, a source no
	// request can set.
	LogItem(sessionID, ledgerKey, itemID, line string)
	// OnlyActiveItem is the session's one work item in progress and the
	// ledger it is on, or empty when it has none or several.
	OnlyActiveItem(sessionID string) (ledgerKey, itemID string)
	SettleWork(sessionID, reason string)
	// Notice queues Agenthail's notice the way every other notice goes: from Agenthail, steered into a busy turn.
	Notice(sessionID, message, key string) error
	LatestTimeline(ctx context.Context, session *surface.Session, adapter surface.Surface, timeout time.Duration) ([]surface.TimelineItem, error)
	// TimelineText is an item's whole text, read from its stored body when the
	// timeline cut it short.
	TimelineText(sessionID string, item surface.TimelineItem) string
	// EventWaits are the pull requests and releases sessions wait on, read in
	// the sweep's request to each host; EventsRead takes each host's read.
	EventWaits() ([]github.Ref, []github.Repo, error)
	EventsRead(host string, watch github.Watch, now time.Time)
}

type Watcher struct {
	store  Store
	host   Host
	log    *log.Logger
	state  watchState
	reads  sync.Mutex
	queue  readQueue
	sweeps int
}

func New(store Store, host Host, logger *log.Logger) *Watcher {
	return &Watcher{store: store, host: host, log: logger}
}

type prHostState struct {
	problem string
	until   time.Time
	backoff time.Duration
}

type watchState struct {
	mu    sync.Mutex
	hosts map[string]*prHostState
}

func (s *watchState) host(name string) *prHostState {
	if s.hosts == nil {
		s.hosts = map[string]*prHostState{}
	}
	if s.hosts[name] == nil {
		s.hosts[name] = &prHostState{}
	}
	return s.hosts[name]
}

func (s *watchState) ready(host string, now time.Time) bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	return !now.Before(s.host(host).until)
}

func (s *watchState) problem(host string) string {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.host(host).problem
}

func (s *watchState) record(host string, now time.Time, watch github.Watch, err error) bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	state := s.host(host)
	before := state.problem
	var unavailable *github.UnavailableError
	var limited *github.RateLimitedError
	switch {
	case err == nil:
		state.problem, state.backoff, state.until = "", 0, time.Time{}
		if watch.RateRemaining < prRateFloor && watch.RateResetAt.After(now) {
			state.until = watch.RateResetAt
		}
	case errors.As(err, &unavailable):
		state.problem = unavailable.Reason
	case errors.As(err, &limited):
		state.backoff = min(max(2*state.backoff, BackoffFirst), prBackoffLongest)
		state.until = now.Add(state.backoff)
		state.problem = fmt.Sprintf("GitHub is rate limiting reads; the next read is at %s", state.until.Local().Format(time.Kitchen))
	}
	return state.problem != before
}

// Watch reads every watched pull request, and every pull request and release
// a session waits on, once, on each GitHub host that is not backing off.
func (w *Watcher) Watch(ctx context.Context, now time.Time) error {
	w.reads.Lock()
	defer w.finishReads(ctx)
	rows, err := w.store.WatchedPRs()
	if err != nil {
		return err
	}
	var unwatched []registry.SessionPR
	if w.sweeps%unwatchedEvery == 0 {
		if unwatched, err = w.store.UnwatchedOpenPRs(); err != nil {
			return err
		}
	}
	w.sweeps++
	refs, releases, err := w.host.EventWaits()
	if err != nil {
		return err
	}
	byHost := map[string][]registry.SessionPR{}
	for _, row := range rows {
		if repo, ok := github.ParseRepo(row.Repo); ok {
			byHost[repo.Host] = append(byHost[repo.Host], row)
		}
	}
	quiet := map[string][]registry.SessionPR{}
	for _, row := range unwatched {
		if repo, ok := github.ParseRepo(row.Repo); ok {
			quiet[repo.Host] = append(quiet[repo.Host], row)
			if _, ok := byHost[repo.Host]; !ok {
				byHost[repo.Host] = nil
			}
		}
	}
	events := map[string]*hostEvents{}
	hostOf := func(host string) *hostEvents {
		if events[host] == nil {
			events[host] = &hostEvents{}
			if _, ok := byHost[host]; !ok {
				byHost[host] = nil
			}
		}
		return events[host]
	}
	for _, ref := range refs {
		hostOf(ref.Host).refs = append(hostOf(ref.Host).refs, ref)
	}
	for _, repo := range releases {
		hostOf(repo.Host).releases = append(hostOf(repo.Host).releases, repo)
	}
	return w.read(ctx, byHost, quiet, events, now)
}

type hostEvents struct {
	refs     []github.Ref
	releases []github.Repo
}

// HostProblem is why the GitHub host is not being read now, or empty.
func (w *Watcher) HostProblem(host string) string {
	return w.state.problem(host)
}

// ReadNow reads one watched open pull request at once, so the caller sees
// what GitHub has now rather than what the last sweep found. A closed one is
// left to the sweep: any read that finds it still closed stops the watch, and
// the person asked for it on. During a sweep the read waits for the sweep's
// own reads to land, so neither overwrites the other.
func (w *Watcher) ReadNow(ctx context.Context, sessionID, repo string, number int) error {
	key := prKey{sessionID: sessionID, repo: repo, number: number}
	w.queue.mu.Lock()
	if !w.reads.TryLock() {
		done := make(chan error, 1)
		w.queue.reads = append(w.queue.reads, queuedRead{key: key, done: done})
		w.queue.mu.Unlock()
		select {
		case err := <-done:
			return err
		case <-ctx.Done():
			return ctx.Err()
		}
	}
	w.queue.mu.Unlock()
	err := w.readOne(ctx, key)
	w.finishReads(ctx)
	return err
}

type prKey struct {
	sessionID, repo string
	number          int
}

type queuedRead struct {
	key  prKey
	done chan<- error
}

type readQueue struct {
	mu    sync.Mutex
	reads []queuedRead
}

// finishReads makes the reads queued while w.reads was held, then releases it.
func (w *Watcher) finishReads(ctx context.Context) {
	for {
		w.queue.mu.Lock()
		reads := w.queue.reads
		w.queue.reads = nil
		if len(reads) == 0 {
			w.reads.Unlock()
			w.queue.mu.Unlock()
			return
		}
		w.queue.mu.Unlock()
		for _, read := range reads {
			read.done <- w.readOne(ctx, read.key)
		}
	}
}

func (w *Watcher) readOne(ctx context.Context, key prKey) error {
	ctx, cancel := context.WithTimeout(ctx, prSweepTimeout)
	defer cancel()
	row, found, err := w.store.SessionPR(key.sessionID, key.repo, key.number)
	if err != nil || !found || !row.Watch || row.State == "closed" || row.State == "merged" {
		return err
	}
	parsed, ok := github.ParseRepo(row.Repo)
	if !ok {
		return nil
	}
	return w.read(ctx, map[string][]registry.SessionPR{parsed.Host: {row}}, nil, nil, time.Now())
}

func (w *Watcher) read(ctx context.Context, byHost, quiet map[string][]registry.SessionPR, events map[string]*hostEvents, now time.Time) error {
	problemChanged, quietRead := false, false
	var failures []error
	for host, hostRows := range byHost {
		if !w.state.ready(host, now) {
			continue
		}
		var refs []github.Ref
		seen := map[github.Ref]bool{}
		for _, row := range append(slices.Clip(hostRows), quiet[host]...) {
			if ref := prRef(row); !seen[ref] {
				seen[ref] = true
				refs = append(refs, ref)
			}
		}
		var releases []github.Repo
		if waited := events[host]; waited != nil {
			for _, ref := range waited.refs {
				if !seen[ref] {
					seen[ref] = true
					refs = append(refs, ref)
				}
			}
			releases = waited.releases
		}
		watch, err := w.host.GitHub().Watch(ctx, host, refs, releases)
		problemChanged = w.state.record(host, now, watch, err) || problemChanged
		if err != nil {
			failures = append(failures, err)
			continue
		}
		if events[host] != nil {
			w.host.EventsRead(host, watch, now)
		}
		for _, row := range hostRows {
			status, found := watch.Statuses[prRef(row)]
			if !found {
				if _, err := w.host.ChangePRs(func(r *registry.Registry) (bool, error) {
					recorded, err := r.RecordPRReadFailure(row.SessionID, row.Repo, row.Number, row.Wakes)
					return recorded && row.ReadFailures+1 == registry.PRReadFailureLimit, err
				}); err != nil {
					return err
				}
				continue
			}
			verdict := decidePR(row, status, watch.Viewer)
			recorded := false
			if _, err := w.host.ChangePRs(func(r *registry.Registry) (bool, error) {
				var err error
				recorded, err = r.RecordPRRead(verdict.row, row.Wakes, now)
				return recorded && (prShownChange(row, verdict.row) || row.ReadFailures >= registry.PRReadFailureLimit), err
			}); err != nil {
				return err
			}
			if !recorded {
				continue
			}
			if len(verdict.reasons) > 0 {
				w.wake(verdict.row, verdict.reasons)
			}
			if line := outcomeLine(row, verdict.row); line != "" {
				w.host.LogItem(row.SessionID, row.ItemLedger, row.ItemID, line)
			}
			if verdict.merged {
				w.settleMerged(row.SessionID, status.HeadRef)
			}
		}
		for _, row := range quiet[host] {
			status, found := watch.Statuses[prRef(row)]
			if !found {
				continue
			}
			seen := decidePR(row, status, watch.Viewer).row
			if _, err := w.host.ChangePRs(func(r *registry.Registry) (bool, error) {
				recorded, err := r.SetPRSeen(row, seen, time.Now())
				quietRead = quietRead || recorded
				return recorded && prShownChange(row, seen), err
			}); err != nil {
				failures = append(failures, err)
			}
		}
	}
	if problemChanged {
		w.host.RowsChanged()
	}
	if quietRead {
		w.host.BoardsRead()
	}
	return errors.Join(failures...)
}

func prRef(row registry.SessionPR) github.Ref {
	repo, _ := github.ParseRepo(row.Repo)
	return github.Ref{Repo: repo, Number: row.Number}
}

func prShownChange(before, after registry.SessionPR) bool {
	return before.Title != after.Title || before.State != after.State || before.HeadSHA != after.HeadSHA || before.Mergeable != after.Mergeable ||
		before.Review != after.Review || before.Checks != after.Checks || before.Watch != after.Watch
}

func (w *Watcher) wake(pr registry.SessionPR, reasons []string) {
	target, owner := pr.SessionID, ""
	if task, found, err := w.store.TaskForChild(pr.SessionID); err == nil && found && task.State != registry.TaskRunning {
		target, owner = task.Parent, w.host.Display(pr.SessionID)
	}
	message := prWakeMessage(owner, pr, reasons)
	key := fmt.Sprintf("pr:%s:%s#%d:%d", pr.SessionID, pr.Repo, pr.Number, pr.Wakes)
	if err := w.host.Notice(target, message, key); err != nil {
		w.log.Printf("pull request wake for %s: %s", w.host.Display(target), err)
	}
}

func (w *Watcher) settleMerged(sessionID, headRef string) {
	record, found, err := w.store.WorkForSession(sessionID)
	if err != nil || !found || record.State != registry.WorkActive || record.Branch != headRef {
		return
	}
	w.host.SettleWork(sessionID, registry.WorkSettledMerged)
}
