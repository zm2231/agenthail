package daemon

import (
	"context"
	"net/http"
	"os"
	"sort"
	"sync"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

const (
	// limitSweepWindow is how far back a session's last activity may lie for
	// a usage-limit stop to be looked for: a weekly limit resets days later.
	limitSweepWindow = 8 * 24 * time.Hour
	limitStopEvery   = 30 * time.Second
)

type limitStops struct {
	mu     sync.Mutex
	seen   map[string]time.Time
	moves  *limitMoves
	claims limitMoveClaims
}

func newLimitStops() *limitStops {
	return &limitStops{seen: map[string]time.Time{}, moves: newLimitMoves()}
}

func (d *Daemon) runLimitStops(ctx context.Context) {
	ticker := time.NewTicker(limitStopEvery)
	defer ticker.Stop()
	d.passLimitStops(ctx, time.Now())
	for {
		select {
		case <-ctx.Done():
			return
		case now := <-ticker.C:
			d.passLimitStops(ctx, now)
		}
	}
}

// passLimitStops records the usage-limit stops of this host's sessions, lets
// each go once the reset its refusal named has passed, and moves a stopped
// session the Claude host runs to a proxy root with room when moves are on.
// Letting a stop go only releases the messages it held; nothing is sent to
// continue the session. Only the host that runs a session acts on it; a
// paired host shows what this one publishes.
func (d *Daemon) passLimitStops(ctx context.Context, now time.Time) {
	d.sweepLimitStops(ctx, now)
	d.releaseResetLimitStops(now)
	if d.moveAfterLimitEnabled() {
		d.moveStoppedSessions(now)
	}
}

func (d *Daemon) releaseResetLimitStops(now time.Time) {
	stops, err := d.Registry.LimitResumes()
	if err != nil {
		d.log.Printf("read usage-limit stops: %s", err)
		return
	}
	for _, stop := range stops {
		if stop.State != registry.LimitResumeWaiting || stop.ResetsAt.IsZero() || now.Before(stop.ResetsAt) {
			continue
		}
		var released bool
		if !d.unlessLimitMoving(stop.SessionID, func() {
			released, err = d.Registry.ReleaseLimitStop(stop.SessionID, stop.TurnID, "", "", now)
		}) {
			continue
		}
		if err != nil {
			d.log.Printf("release the usage-limit stop of %s at its reset: %s", d.resolveDisplay(stop.SessionID), err)
			continue
		}
		if released {
			d.limitStopChanged(stop.SessionID)
		}
	}
}

// moveStoppedSessions starts at most one move per account a pass, newest
// refusal first, each only once per stop.
func (d *Daemon) moveStoppedSessions(now time.Time) {
	stops, err := d.Registry.LimitResumes()
	if err != nil {
		d.log.Printf("read usage-limit stops: %s", err)
		return
	}
	sort.SliceStable(stops, func(i, j int) bool { return stops[i].RefusedAt.After(stops[j].RefusedAt) })
	var view *proxyView
	moved := map[string]bool{}
	for _, stop := range stops {
		if stop.State != registry.LimitResumeWaiting || stop.Attempts > 0 || moved[stop.AccountKey] {
			continue
		}
		if view == nil {
			read := d.readProxyView(now)
			view = &read
		}
		if root, ok := d.limitMoveTarget(*view, stop, now); ok && d.moveLimitedSession(stop, root, now) {
			moved[stop.AccountKey] = true
		}
	}
}

// sweepLimitStops reads the transcript of each local Claude session that
// changed recently and since the last pass, recording a usage-limit stop and
// forgetting one that something ran after. It reads transcripts only, so a
// pass asks nothing of the sessions' processes or of Claude.
func (d *Daemon) sweepLimitStops(ctx context.Context, now time.Time) {
	sessions, err := d.Registry.ListSessionsOf(surface.KindClaude)
	if err != nil {
		d.log.Printf("list sessions for usage-limit stops: %s", err)
		return
	}
	recorded := map[string]registry.LimitResume{}
	if stops, err := d.Registry.LimitResumes(); err == nil {
		for _, stop := range stops {
			recorded[stop.SessionID] = stop
		}
	}
	transcripts := map[surface.UsageLimitReader]func(*surface.Session) string{}
	for i := range sessions {
		session := &sessions[i]
		if session.Surface != surface.KindClaude {
			continue
		}
		adapter, err := d.adapters().For(session)
		if err != nil {
			continue
		}
		reader, ok := adapter.(surface.UsageLimitReader)
		if !ok {
			continue
		}
		if transcripts[reader] == nil {
			transcripts[reader] = reader.UsageLimitTranscripts()
		}
		transcript := transcripts[reader](session)
		changed, recent := d.limitStops.transcriptChanged(session.ID, transcript, now)
		if _, stopped := recorded[session.ID]; !recent && !stopped {
			continue
		}
		if !changed {
			continue
		}
		operationCtx, cancel := context.WithTimeout(ctx, surfaceOperationTimeout)
		evidence, err := reader.ReadUsageLimit(operationCtx, session, transcript)
		cancel()
		if err != nil {
			d.limitStops.forget(session.ID)
			continue
		}
		if stop := evidence.Stop; stop != nil {
			if d.scriptedRun(adapter, session) {
				continue
			}
			if err := d.Registry.RecordLimitStop(*session, evidence.Account, *stop); err != nil {
				d.log.Printf("record usage-limit stop of %s: %s", d.resolveDisplay(session.ID), err)
			}
			continue
		}
		if stop, stopped := recorded[session.ID]; stopped {
			if err := d.Registry.ClearLimitStop(session.ID, stop.TurnID); err != nil {
				d.log.Printf("clear usage-limit stop of %s: %s", d.resolveDisplay(session.ID), err)
			}
		}
	}
	d.limitStops.moves.forget()
}

// releaseMovedLimitStop lets a stop go once its session moved to another
// root, with the notice that has it continue there.
func (d *Daemon) releaseMovedLimitStop(sessionID string) {
	stop, found, err := d.Registry.LimitResumeFor(sessionID)
	if err != nil || !found || stop.State != registry.LimitResumeWaiting {
		return
	}
	released, err := d.Registry.ReleaseLimitStop(stop.SessionID, stop.TurnID, surface.LimitResumeNotice(), "limit-resume:"+stop.SessionID+":"+stop.TurnID, time.Now())
	if err != nil {
		d.log.Printf("release the usage-limit stop of %s after its move: %s", d.resolveDisplay(sessionID), err)
		return
	}
	if released {
		d.limitStopChanged(sessionID)
	}
}

func (d *Daemon) doLimitResume(sessionID string) (actionResult, error) {
	stop, found, err := d.Registry.LimitResumeFor(sessionID)
	if err != nil {
		return actionResult{}, actionFailed(http.StatusInternalServerError, "internal_error", err.Error())
	}
	if !found || stop.State != registry.LimitResumeWaiting {
		return actionResult{}, actionFailed(http.StatusConflict, "conflict", "this session is not stopped by a usage limit")
	}
	released, moving, err := d.resumeLimitStop(stop)
	if moving {
		return actionResult{}, actionFailed(http.StatusConflict, "conflict", "this session is moving to another Claude account")
	}
	if err != nil {
		return actionResult{}, actionFailed(http.StatusInternalServerError, "internal_error", err.Error())
	}
	if !released {
		return actionResult{}, actionFailed(http.StatusConflict, "conflict", "the session's usage-limit stop changed; check it again")
	}
	return actionOK(map[string]any{"ok": true}), nil
}

// A session that is moving is left to its move.
func (d *Daemon) releaseProxyLimitStops(proxy string, now time.Time) ([]string, error) {
	stops, err := d.Registry.LimitResumes()
	if err != nil {
		return nil, err
	}
	view := d.readProxyView(now)
	released := []string{}
	for _, stop := range stops {
		if stop.State != registry.LimitResumeWaiting || view.rootProxy(stop.AccountKey) != proxy {
			continue
		}
		ok, _, err := d.resumeLimitStop(stop)
		if err != nil {
			return released, err
		}
		if ok {
			released = append(released, stop.SessionID)
		}
	}
	return released, nil
}

func (d *Daemon) resumeLimitStop(stop registry.LimitResume) (released, moving bool, err error) {
	if !d.unlessLimitMoving(stop.SessionID, func() {
		released, err = d.Registry.ReleaseLimitStop(stop.SessionID, stop.TurnID, surface.LimitResumeNotice(), "limit-resume:"+stop.SessionID+":"+stop.TurnID, time.Now())
	}) {
		return false, true, nil
	}
	if released {
		d.limitStopChanged(stop.SessionID)
	}
	return released, false, err
}

func (d *Daemon) limitStopChanged(sessionID string) {
	d.limitStops.moves.forget()
	d.publishEvent("state.changed", sessionID, map[string]string{"source": "limit-stop"})
	d.requestObservation()
}

// transcriptChanged reports whether a session's transcript changed since the
// last pass and whether it changed within the sweep window. A session with no
// transcript has nothing to read.
func (l *limitStops) transcriptChanged(sessionID, transcript string, now time.Time) (bool, bool) {
	if transcript == "" {
		return false, false
	}
	info, err := os.Stat(transcript)
	if err != nil {
		return false, false
	}
	stamp := info.ModTime()
	recent := now.Sub(stamp) < limitSweepWindow
	l.mu.Lock()
	defer l.mu.Unlock()
	if previous, ok := l.seen[sessionID]; ok && previous.Equal(stamp) {
		return false, recent
	}
	l.seen[sessionID] = stamp
	return true, recent
}

func (l *limitStops) forget(sessionID string) {
	l.mu.Lock()
	defer l.mu.Unlock()
	delete(l.seen, sessionID)
}

// dashboardLimitResume is a session's usage-limit stop as clients show it.
// A released stop is not shown: its reset passed or the session moved.
// ResetsAt is the reset the refusal named.
type dashboardLimitResume struct {
	State     registry.LimitResumeState `json:"state"`
	RefusedAt time.Time                 `json:"refusedAt"`
	ResetsAt  time.Time                 `json:"resetsAt,omitzero"`
	MoveTo    *limitMoveOffer           `json:"moveTo,omitempty"`
}

func sameLimitResume(a, b *dashboardLimitResume) bool {
	if a == nil || b == nil {
		return a == b
	}
	return a.State == b.State && a.RefusedAt.Equal(b.RefusedAt) && a.ResetsAt.Equal(b.ResetsAt) && sameLimitMoveOffer(a.MoveTo, b.MoveTo)
}

func (d *Daemon) limitResumeRow(sessionID string) *dashboardLimitResume {
	if d.limitResumesRead != nil {
		d.limitResumesRead()
	}
	stop, found, err := d.Registry.LimitResumeFor(sessionID)
	if err != nil || !found || stop.State == registry.LimitResumeReleased {
		return nil
	}
	return d.newLimitResumeProjection(time.Now()).row(stop)
}

// limitResumeRows reads every shown stop at once, so a catalog pass reads
// them once however many sessions it projects.
func (d *Daemon) limitResumeRows() (map[string]*dashboardLimitResume, error) {
	if d.limitResumesRead != nil {
		d.limitResumesRead()
	}
	stops, err := d.Registry.LimitResumes()
	if err != nil {
		return nil, err
	}
	rows := map[string]*dashboardLimitResume{}
	projection := d.newLimitResumeProjection(time.Now())
	for _, stop := range stops {
		if stop.State != registry.LimitResumeReleased {
			rows[stop.SessionID] = projection.row(stop)
		}
	}
	return rows, nil
}

// limitResumeProjection shows stops as clients see them, reading the roots
// and the proxies' cached accounts once, and only once a waiting stop needs
// them, for every stop it shows.
type limitResumeProjection struct {
	d      *Daemon
	now    time.Time
	read   bool
	offers map[string]*limitMoveOffer
}

func (d *Daemon) newLimitResumeProjection(now time.Time) *limitResumeProjection {
	return &limitResumeProjection{d: d, now: now}
}

func (p *limitResumeProjection) row(stop registry.LimitResume) *dashboardLimitResume {
	row := &dashboardLimitResume{State: stop.State, RefusedAt: stop.RefusedAt, ResetsAt: stop.ResetsAt}
	if stop.State != registry.LimitResumeWaiting {
		return row
	}
	if !p.read {
		p.read = true
		p.offers = p.d.cachedLimitMoveOffers(p.d.readProxyView(p.now), p.now)
	}
	row.MoveTo = p.offers[stop.SessionID]
	return row
}
