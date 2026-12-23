package daemon

import (
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"sync/atomic"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/registry/registrytest"
	"github.com/zm2231/agenthail/internal/surface"
)

type limitFixture struct {
	t    *testing.T
	d    *Daemon
	r    *registry.Registry
	fake *daemonSurface
	dir  string
}

func newLimitFixture(t *testing.T, ids ...string) *limitFixture {
	t.Helper()
	r, err := registry.Open(registrytest.Path(t))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { r.Close() })
	f := &limitFixture{t: t, r: r, dir: t.TempDir()}
	f.fake = &daemonSurface{kind: surface.KindClaude, sessions: map[string]surface.Session{}, observations: map[string]*surface.TurnObservation{}, accepted: true}
	for _, id := range ids {
		session := surface.Session{ID: id, Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Status: surface.StatusIdle, Transcript: filepath.Join(f.dir, id+".jsonl")}
		if err := os.WriteFile(session.Transcript, []byte("{}\n"), 0o600); err != nil {
			t.Fatal(err)
		}
		if err := r.RecordObservedSession(session); err != nil {
			t.Fatal(err)
		}
		f.fake.sessions[id] = session
	}
	f.d = newTestDaemon(t, r, []surface.Surface{f.fake})
	return f
}

func (f *daemonSurface) UsageLimitTranscripts() func(*surface.Session) string {
	f.listings.Add(1)
	return func(session *surface.Session) string {
		if session.Transcript != "" {
			return session.Transcript
		}
		return f.transcripts[session.ID]
	}
}

func (f *daemonSurface) ReadUsageLimit(_ context.Context, session *surface.Session, _ string) (surface.UsageLimitEvidence, error) {
	f.limitReads.Add(1)
	if f.limitFails[session.ID] {
		return surface.UsageLimitEvidence{}, errors.New("the transcript could not be read")
	}
	observation := f.observations[session.ID]
	if observation == nil {
		return surface.UsageLimitEvidence{}, nil
	}
	return surface.UsageLimitEvidence{Account: observation.UsageAccount, SettledAt: observation.SettledAt, Stop: observation.LimitStop}, nil
}

func (f *daemonSurface) UsageLimitRules() int { return f.limitRules }

func (f *limitFixture) restart() {
	f.d = newTestDaemon(f.t, f.r, []surface.Surface{f.fake})
	f.fake.limitReads.Store(0)
}

func (f *limitFixture) observe(id string, at time.Time, observation *surface.TurnObservation) {
	f.t.Helper()
	f.fake.observations[id] = observation
	if err := os.Chtimes(filepath.Join(f.dir, id+".jsonl"), at, at); err != nil {
		f.t.Fatal(err)
	}
}

func (f *limitFixture) refused(id, account, turn string, refusedAt, resetsAt time.Time) {
	f.observe(id, refusedAt, &surface.TurnObservation{Status: surface.StatusIdle, UsageAccount: account, LimitStop: &surface.LimitStop{TurnID: turn, RefusedAt: refusedAt, ResetsAt: resetsAt}})
}

func (f *limitFixture) pass(now time.Time) {
	f.d.passLimitStops(context.Background(), now)
}

func (f *limitFixture) state(id string) registry.LimitResumeState {
	f.t.Helper()
	stop, found, err := f.r.LimitResumeFor(id)
	if err != nil {
		f.t.Fatal(err)
	}
	if !found {
		return ""
	}
	return stop.State
}

func (f *limitFixture) queued(id string) []string {
	f.t.Helper()
	rows, err := f.r.ListQueue(false, nil)
	if err != nil {
		f.t.Fatal(err)
	}
	var messages []string
	for _, row := range rows {
		if row.SessionID == id {
			messages = append(messages, row.Message)
		}
	}
	return messages
}

func TestAStopHoldsMessagesUntilItsOwnResetThenLetsThemGoWithNoNotice(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	f := newLimitFixture(t, "worker")
	refusedAt := time.Now().Add(-30 * time.Minute).Truncate(time.Second)
	resetsAt := refusedAt.Add(time.Hour)
	f.refused("worker", "/roots/work", "u1", refusedAt, resetsAt)
	f.pass(refusedAt.Add(time.Minute))
	if _, err := f.r.QueueMessageWithKey("worker", "next step", ""); err != nil {
		t.Fatal(err)
	}
	if claimed, err := f.r.ClaimNextMessage("worker", resetsAt.Add(-time.Minute)); err != nil || claimed != nil {
		t.Fatalf("a message reached the session before its reset: %+v err=%v", claimed, err)
	}
	listed := viewRow(t, f.d, "worker")
	if stop := listed.LimitResume; stop == nil || !stop.ResetsAt.Equal(resetsAt) || !stop.RefusedAt.Equal(refusedAt) {
		t.Fatalf("limitResume=%+v, want the refusal and its own reset", listed.LimitResume)
	}
	if display := listed.Display; display == nil || display.Kind != "limited" || display.ResetsAt == nil || !display.ResetsAt.Equal(resetsAt) {
		t.Fatalf("display=%+v, want limited with the limit's reset", listed.Display)
	}

	f.pass(resetsAt.Add(time.Second))
	if state := f.state("worker"); state != registry.LimitResumeReleased {
		t.Fatalf("state=%q after its reset passed, want released", state)
	}
	if queued := f.queued("worker"); len(queued) != 1 || queued[0] != "next step" {
		t.Fatalf("queued=%q, want only the held message", queued)
	}
	if claimed, err := f.r.ClaimNextMessage("worker", resetsAt.Add(time.Second)); err != nil || claimed == nil || claimed.Message != "next step" {
		t.Fatalf("the held message did not go after the reset: %+v err=%v", claimed, err)
	}
	if listed := viewRow(t, f.d, "worker"); listed.LimitResume != nil {
		t.Fatalf("a released stop is still shown: %+v", listed.LimitResume)
	}
}

func TestResumeNowLetsAStopGoBeforeItsResetWithTheNotice(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	f := newLimitFixture(t, "worker")
	refusedAt := time.Now().Add(-time.Minute).Truncate(time.Second)
	f.refused("worker", "/roots/work", "u1", refusedAt, refusedAt.Add(5*time.Hour))
	f.pass(refusedAt.Add(time.Second))
	if _, err := f.d.doLimitResume("worker"); err != nil {
		t.Fatal(err)
	}
	if state := f.state("worker"); state != registry.LimitResumeReleased {
		t.Fatalf("state=%q, want released", state)
	}
	if queued := f.queued("worker"); len(queued) != 1 || queued[0] != surface.LimitResumeNotice() {
		t.Fatalf("queued=%q, want the notice", queued)
	}
	if _, err := f.d.doLimitResume("worker"); err == nil {
		t.Fatal("a released stop was resumed again")
	}
}

func TestAnUnchangedTranscriptIsNotReadAgain(t *testing.T) {
	f := newLimitFixture(t, "worker")
	refusedAt := time.Now().Add(-time.Hour).Truncate(time.Second)
	f.refused("worker", "/roots/work", "u1", refusedAt, refusedAt.Add(time.Hour))
	f.pass(refusedAt.Add(time.Minute))
	f.pass(refusedAt.Add(2 * time.Minute))
	if reads := f.fake.limitReads.Load(); reads != 1 {
		t.Fatalf("read %d times", reads)
	}
}

func TestARestartReadsOnlyTheTranscriptsStillDue(t *testing.T) {
	now := time.Now().Truncate(time.Second)
	at := now.Add(-time.Hour)
	f := newLimitFixture(t, "unchanged", "changed", "failed", "just-written")
	settled := &surface.TurnObservation{Status: surface.StatusIdle, SettledAt: at}
	for _, id := range []string{"unchanged", "changed", "failed"} {
		f.observe(id, at, settled)
	}
	f.observe("just-written", now.Add(-time.Second), settled)
	f.fake.limitFails = map[string]bool{"failed": true}
	f.pass(now)

	f.restart()
	f.fake.limitFails = nil
	f.refused("changed", "/roots/work", "u1", at.Add(time.Minute), now.Add(time.Hour))
	f.refused("failed", "/roots/work", "u2", at, now.Add(time.Hour))
	f.refused("just-written", "/roots/work", "u3", now.Add(-time.Second), now.Add(time.Hour))
	f.pass(now.Add(time.Minute))
	if reads := f.fake.limitReads.Load(); reads != 3 {
		t.Fatalf("read %d transcripts after a restart; want the changed, the failed and the one written as the last pass began", reads)
	}
	for _, id := range []string{"changed", "failed", "just-written"} {
		if state := f.state(id); state != registry.LimitResumeWaiting {
			t.Fatalf("%s: state=%q, want waiting", id, state)
		}
	}

	f.restart()
	f.pass(now.Add(2 * time.Minute))
	if reads := f.fake.limitReads.Load(); reads != 0 {
		t.Fatalf("read %d unchanged transcripts after a restart", reads)
	}

	f.restart()
	f.fake.limitRules++
	f.pass(now.Add(3 * time.Minute))
	f.pass(now.Add(4 * time.Minute))
	if reads := f.fake.limitReads.Load(); reads != 4 {
		t.Fatalf("read %d transcripts under new rules; want each of the 4 once", reads)
	}
}

func TestASessionWhoseRowNamesNoTranscriptIsReadFromTheOneItHas(t *testing.T) {
	f := newLimitFixture(t, "worker")
	session := f.fake.sessions["worker"]
	f.fake.transcripts = map[string]string{"worker": session.Transcript}
	session.Transcript = ""
	if err := f.r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	refusedAt := time.Now().Add(-time.Hour).Truncate(time.Second)
	f.refused("worker", "/roots/work", "u1", refusedAt, refusedAt.Add(2*time.Hour))
	f.pass(refusedAt.Add(time.Minute))
	if state := f.state("worker"); state != registry.LimitResumeWaiting {
		t.Fatalf("state=%q, want waiting", state)
	}
}

func TestASessionWithoutATranscriptIsNotReadEachPass(t *testing.T) {
	f := newLimitFixture(t)
	session := surface.Session{ID: "exited", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, PID: 1 << 30, Status: surface.StatusIdle}
	if err := f.r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	f.fake.sessions["exited"] = session
	now := time.Now()
	for pass := range 3 {
		f.pass(now.Add(time.Duration(pass) * limitStopEvery))
	}
	if reads, observed := f.fake.limitReads.Load(), f.fake.observeCalls.Load(); reads != 0 || observed != 0 {
		t.Fatalf("read %d and observed %d times", reads, observed)
	}
}

func TestTheCatalogReadsUsageLimitStopsOncePerPassWhateverItsSize(t *testing.T) {
	reads := func(count int) int {
		t.Helper()
		ids := make([]string, count)
		for index := range ids {
			ids[index] = fmt.Sprintf("worker-%02d", index)
		}
		f := newLimitFixture(t, ids...)
		refusedAt := time.Now().Add(-time.Minute).Truncate(time.Second)
		for _, id := range ids {
			if err := f.r.RecordLimitStop(f.fake.sessions[id], "/roots/work", surface.LimitStop{TurnID: "u1", RefusedAt: refusedAt, ResetsAt: refusedAt.Add(time.Hour)}); err != nil {
				t.Fatal(err)
			}
		}
		var read atomic.Int32
		f.d.limitResumesRead = func() { read.Add(1) }
		f.d.discoverCatalog(context.Background())
		state, err := f.d.dashboardState(context.Background())
		if err != nil {
			t.Fatal(err)
		}
		shown := 0
		for _, row := range state.Sessions {
			if row.LimitResume != nil && row.LimitResume.State == registry.LimitResumeWaiting {
				shown++
			}
		}
		if shown != count {
			t.Fatalf("%d of %d stopped sessions show their stop", shown, count)
		}
		return int(read.Load())
	}
	small, large := reads(2), reads(40)
	if small != large || small > 3 {
		t.Fatalf("stop reads: %d for 2 sessions, %d for 40", small, large)
	}
}

func TestALimitSweepListsTranscriptsOnceForAllItsSessions(t *testing.T) {
	f := newLimitFixture(t, "first", "second", "third")
	at := time.Now().Add(-time.Minute)
	for _, id := range []string{"first", "second", "third"} {
		f.observe(id, at, &surface.TurnObservation{Status: surface.StatusIdle, SettledAt: at})
	}
	f.pass(time.Now())
	if reads := f.fake.limitReads.Load(); reads != 3 {
		t.Fatalf("read %d sessions' limits, want all 3", reads)
	}
	if listings := f.fake.listings.Load(); listings != 1 {
		t.Fatalf("listed transcripts %d times in one sweep", listings)
	}
}
