package daemon

import (
	"context"
	"maps"
	"net/http"
	"os"
	"slices"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

const (
	// limitSweepWindow is how far back a session's last activity may lie for
	// a usage-limit stop to be looked for: a weekly limit resets days later.
	limitSweepWindow = 8 * 24 * time.Hour
	limitStopEvery   = 30 * time.Second
	// limitReadSettle is how long before a pass a transcript must have last
	// changed for its read to count: a file system may record times to the
	// second or two, so a later change can carry the same time.
	limitReadSettle = 2 * time.Second
)

type limitStops struct {
	seen   map[string]registry.UsageLimitRead
	offers *limitOffers
	claims limitSwitchClaims
}

func newLimitStops() *limitStops {
	return &limitStops{offers: newLimitOffers()}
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
// each go once the reset its refusal named has passed, and switches a stopped
// session on a named proxy account, its own or its project's, to another
// account of that proxy with room when switches are on.
// Letting a stop go only releases the messages it held; nothing is sent to
// continue the session. Only the host that runs a session acts on it; a
// paired host shows what this one publishes.
func (d *Daemon) passLimitStops(ctx context.Context, now time.Time) {
	d.sweepLimitStops(ctx, now)
	d.releaseResetLimitStops(now)
	if d.switchAfterLimitEnabled() {
		d.switchStoppedSessions(now)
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
		if !d.unlessLimitSwitching(stop.SessionID, func() {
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

// sweepLimitStops reads the transcript of each local Claude session that
// changed recently and since it was last read, by this run or one before,
// recording a usage-limit stop and forgetting one that something ran after. It
// reads transcripts only, so a pass asks nothing of the sessions' processes or
// of Claude.
func (d *Daemon) sweepLimitStops(ctx context.Context, now time.Time) {
	sessions, err := d.Registry.ListSessionsOf(surface.KindClaude)
	if err != nil {
		d.log.Printf("list sessions for usage-limit stops: %s", err)
		return
	}
	if d.limitStops.seen == nil {
		if d.limitStops.seen, err = d.Registry.UsageLimitReads(); err != nil {
			d.log.Printf("read which transcripts were searched for usage-limit stops: %s", err)
			return
		}
	}
	done := map[string]registry.UsageLimitRead{}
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
		if transcript == "" {
			continue
		}
		info, err := os.Stat(transcript)
		if err != nil {
			continue
		}
		if _, stopped := recorded[session.ID]; !stopped && now.Sub(info.ModTime()) >= limitSweepWindow {
			continue
		}
		read := registry.UsageLimitRead{Transcript: transcript, ModifiedNS: info.ModTime().UnixNano(), Size: info.Size(), Rules: reader.UsageLimitRules()}
		if d.limitStops.seen[session.ID] == read {
			continue
		}
		operationCtx, cancel := context.WithTimeout(ctx, surfaceOperationTimeout)
		evidence, err := reader.ReadUsageLimit(operationCtx, session, transcript)
		cancel()
		if err != nil {
			continue
		}
		if stop := evidence.Stop; stop != nil {
			if !d.scriptedRun(adapter, session) {
				err = d.Registry.RecordLimitStop(*session, evidence.Account, *stop)
			}
		} else if stop, stopped := recorded[session.ID]; stopped {
			err = d.Registry.ClearLimitStop(session.ID, stop.TurnID)
		}
		if err != nil {
			d.log.Printf("record what %s says about usage limits: %s", d.resolveDisplay(session.ID), err)
			continue
		}
		if now.Sub(info.ModTime()) >= limitReadSettle {
			done[session.ID] = read
		}
	}
	if err := d.Registry.SaveUsageLimitReads(done); err != nil {
		d.log.Printf("save which transcripts were searched for usage-limit stops: %s", err)
	}
	maps.Copy(d.limitStops.seen, done)
	d.limitStops.offers.forget()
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
	pooled, err := d.Registry.PooledSessions(proxy)
	if err != nil {
		return nil, err
	}
	view := d.readProxyView(now)
	released := []string{}
	for _, stop := range stops {
		if stop.State != registry.LimitResumeWaiting || (view.rootProxy(stop.AccountKey) != proxy && !slices.Contains(pooled, stop.SessionID)) {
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
	if !d.unlessLimitSwitching(stop.SessionID, func() {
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
	d.limitStops.offers.forget()
	d.publishEvent("state.changed", sessionID, map[string]string{"source": "limit-stop"})
	d.requestObservation()
}

// dashboardLimitResume is a session's usage-limit stop as clients show it.
// A released stop is not shown: its reset passed or the session moved.
// ResetsAt is the reset the refusal named.
type dashboardLimitResume struct {
	State     registry.LimitResumeState `json:"state"`
	RefusedAt time.Time                 `json:"refusedAt"`
	ResetsAt  time.Time                 `json:"resetsAt,omitzero"`
	SwitchTo  *limitSwitchOffer         `json:"switchTo,omitempty"`
}

func sameLimitResume(a, b *dashboardLimitResume) bool {
	if a == nil || b == nil {
		return a == b
	}
	return a.State == b.State && a.RefusedAt.Equal(b.RefusedAt) && a.ResetsAt.Equal(b.ResetsAt) && sameLimitSwitchOffer(a.SwitchTo, b.SwitchTo)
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
	offers map[string]*limitSwitchOffer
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
		p.offers = p.d.cachedLimitSwitchOffers(p.d.readProxyView(p.now), p.now)
	}
	row.SwitchTo = p.offers[stop.SessionID]
	return row
}
