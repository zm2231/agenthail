package daemon

import (
	"fmt"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/testkit"
)

type queuedWake struct{ message, source string }

func queuedFor(t *testing.T, r *registry.Registry, session, containing string) []queuedWake {
	t.Helper()
	rows, err := r.ListQueue(true, nil)
	if err != nil {
		t.Fatal(err)
	}
	var out []queuedWake
	for _, row := range rows {
		if row.SessionID == session && strings.Contains(row.Message, containing) {
			out = append(out, queuedWake{message: row.Message, source: row.SourceSessionID})
		}
	}
	return out
}

func setWakeup(t *testing.T, f *mcpAnswerFixture, args map[string]any) int64 {
	t.Helper()
	out, refused := callMCP(t, f.worker, "agenthail_wakeup", args)
	if refused {
		t.Fatalf("wakeup %v refused: %v", args, out)
	}
	wakeup, _ := out["wakeup"].(map[string]any)
	id, _ := wakeup["id"].(float64)
	if id == 0 {
		t.Fatalf("wakeup %v answered %v, with no id", args, out)
	}
	return int64(id)
}

func pendingWakeups(t *testing.T, f *mcpAnswerFixture) []any {
	t.Helper()
	out, refused := callMCP(t, f.worker, "agenthail_wakeup", map[string]any{"list": true})
	if refused {
		t.Fatalf("list refused: %v", out)
	}
	listed, _ := out["wakeups"].([]any)
	return listed
}

func TestAWakeupAnAgentSetsForItselfFiresOnceAtItsTimeAndSaysHowLate(t *testing.T) {
	f, _, _ := eventWaitFixture(t)
	now := time.Now()
	setWakeup(t, f, map[string]any{"target": "me", "after": 30, "message": "Check the release"})
	if listed := pendingWakeups(t, f); len(listed) != 1 {
		t.Fatalf("pending wakeups = %v, want the one set", listed)
	}
	f.d.sweepWakeups(t.Context(), now.Add(29*time.Minute))
	if wakes := queuedFor(t, f.r, "worker", "wakeup"); len(wakes) != 0 {
		t.Fatalf("the wakeup fired early: %v", wakes)
	}
	f.d.sweepWakeups(t.Context(), now.Add(3*time.Hour))
	f.d.sweepWakeups(t.Context(), now.Add(4*time.Hour))
	wakes := queuedFor(t, f.r, "worker", "wakeup")
	if len(wakes) != 1 || !strings.HasPrefix(wakes[0].message, "[agenthail] Your wakeup is due") || !strings.Contains(wakes[0].message, "late: Agenthail was not running then") || !strings.HasSuffix(wakes[0].message, "\nCheck the release") || wakes[0].source != surface.SystemSessionID {
		t.Fatalf("the wakeup queued %+v, want one notice from Agenthail with its message and how late it is", wakes)
	}
	if listed := pendingWakeups(t, f); len(listed) != 0 {
		t.Fatalf("a fired wakeup is still pending: %v", listed)
	}
}

func TestAWakeupForAnotherSessionArrivesAsTheSettersMessage(t *testing.T) {
	f, _, _ := eventWaitFixture(t)
	now := time.Now()
	setWakeup(t, f, map[string]any{"target": "lead", "at": now.Add(time.Hour).Format(time.RFC3339), "message": "Merge window opens"})
	f.d.sweepWakeups(t.Context(), now.Add(2*time.Hour))
	f.d.sweepWakeups(t.Context(), now.Add(3*time.Hour))
	history, err := f.r.ListHistory(50, "lead")
	if err != nil {
		t.Fatal(err)
	}
	var sent []registry.HistoryEntry
	for _, entry := range history {
		if entry.Kind == "sent" && strings.Contains(entry.Message, "Merge window opens") {
			sent = append(sent, entry)
		}
	}
	if len(sent) != 1 || sent[0].SourceSessionID != "worker" || !strings.HasPrefix(sent[0].Message, "Wakeup set at ") {
		t.Fatalf("the lead was sent %+v, want one message from the worker", sent)
	}
}

func TestACancelledWakeupNeverFiresAndOnlyItsTwoSessionsMayCancelIt(t *testing.T) {
	f, _, _ := eventWaitFixture(t)
	id := setWakeup(t, f, map[string]any{"target": "me", "after": "10"})
	if out, refused := callMCP(t, f.worker, "agenthail_wakeup", map[string]any{"cancel": id + 100}); !refused || !strings.Contains(fmt.Sprint(out), "No pending wakeup") {
		t.Fatalf("cancelling an unknown wakeup answered %v", out)
	}
	if _, err := f.r.CancelWakeup(id, "someone-else", time.Now()); err != registry.ErrWakeupNotYours {
		t.Fatalf("a third session cancelled the wakeup: %v", err)
	}
	if out, refused := callMCP(t, f.worker, "agenthail_wakeup", map[string]any{"cancel": id}); refused {
		t.Fatalf("cancel refused: %v", out)
	}
	f.d.sweepWakeups(t.Context(), time.Now().Add(time.Hour))
	if wakes := queuedFor(t, f.r, "worker", "wakeup"); len(wakes) != 0 {
		t.Fatalf("a cancelled wakeup fired: %v", wakes)
	}
}

func TestAWakeupForASessionArchivedByItsTimeTellsTheSetterInstead(t *testing.T) {
	f, _, _ := eventWaitFixture(t)
	setWakeup(t, f, map[string]any{"target": "lead", "after": 5, "message": "Ping"})
	if err := f.r.ArchiveSession("lead", time.Now()); err != nil {
		t.Fatal(err)
	}
	f.d.sweepWakeups(t.Context(), time.Now().Add(time.Hour))
	if wakes := queuedFor(t, f.r, "lead", "Ping"); len(wakes) != 0 {
		t.Fatalf("an archived session was sent the wakeup: %v", wakes)
	}
	told := queuedFor(t, f.r, "worker", "wasn't delivered")
	if len(told) != 1 || !strings.Contains(told[0].message, "Your wakeup for ") || !strings.Contains(told[0].message, "wasn't delivered: it's archived.") {
		t.Fatalf("the setter was told %+v", told)
	}
}

func TestAWakeupWhoseSetterWasArchivedStillArrivesFromAgenthail(t *testing.T) {
	f, _, _ := eventWaitFixture(t)
	setWakeup(t, f, map[string]any{"target": "lead", "after": 5, "message": "Ping"})
	if err := f.r.ArchiveSession("worker", time.Now()); err != nil {
		t.Fatal(err)
	}
	f.d.sweepWakeups(t.Context(), time.Now().Add(time.Hour))
	wakes := queuedFor(t, f.r, "lead", "Ping")
	if len(wakes) != 1 || wakes[0].source != surface.SystemSessionID || !strings.Contains(wakes[0].message, "It is archived now, so Agenthail delivers it.") {
		t.Fatalf("the lead got %+v, want one notice from Agenthail", wakes)
	}
}

func TestAWakeupIsRefusedWithoutATimeAgenthailCanReadOrATarget(t *testing.T) {
	f, _, _ := eventWaitFixture(t)
	for _, c := range []struct {
		args map[string]any
		says string
	}{
		{map[string]any{"target": "me", "at": "17:00"}, "A clock time alone is refused"},
		{map[string]any{"target": "me"}, "Say when"},
		{map[string]any{"after": 5}, "target is who to wake"},
		{map[string]any{"target": "me", "after": 8 * 24 * 60}, "more than 7 days away"},
		{map[string]any{"target": "me", "at": time.Now().Add(30 * time.Second).Format(time.RFC3339)}, "less than a minute away"},
		{map[string]any{"target": "nobody-here", "after": 5}, ""},
		{map[string]any{"list": true, "cancel": 3}, "one at a time"},
	} {
		out, refused := callMCP(t, f.worker, "agenthail_wakeup", c.args)
		if !refused || !strings.Contains(fmt.Sprint(out), c.says) {
			t.Errorf("wakeup %v: refused %v with %v, want it to say %q", c.args, refused, out, c.says)
		}
	}
}

func TestAWakeupReachesALeadOnAPairedHostAsTheSettersMessage(t *testing.T) {
	h := newHostTargets(t, false)
	out, refused := callMCP(t, h.caller, "agenthail_wakeup", map[string]any{"target": "@lead", "after": 1, "message": "the nightly build is due"})
	if refused {
		t.Fatalf("a wakeup for a lead on a paired host refused: %v", out)
	}
	h.local.daemon.sweepWakeups(t.Context(), time.Now().Add(2*time.Minute))
	testkit.Eventually(t, "the wakeup reached the lead on the paired host", 15*time.Second, func() bool { return h.reached("the nightly build is due") })
	if !slices.Contains(h.remote.fake.senders(), surface.UnrepliableSender(mustHostID(t, h.local), "local-a", "").ID) {
		t.Fatalf("senders=%q, want the setter named by its host", h.remote.fake.senders())
	}
}

func TestAWakeupBeingDeliveredCannotBeCancelledAndOneLeftClaimedIsTakenOverOnce(t *testing.T) {
	f, _, _ := eventWaitFixture(t)
	id := setWakeup(t, f, map[string]any{"target": "me", "after": 1, "message": "Look again"})
	w, err := f.r.Wakeup(id)
	if err != nil {
		t.Fatal(err)
	}
	if claimed, err := f.r.ClaimWakeup(w, time.Now()); err != nil || !claimed {
		t.Fatalf("claim = %v, %v", claimed, err)
	}
	if out, refused := callMCP(t, f.worker, "agenthail_wakeup", map[string]any{"cancel": id}); !refused || !strings.Contains(fmt.Sprint(out), "being delivered now") {
		t.Fatalf("a cancel while the wakeup is being delivered answered %v", out)
	}
	f.d.sweepWakeups(t.Context(), time.Now().Add(90*time.Second))
	if wakes := queuedFor(t, f.r, "worker", "Look again"); len(wakes) != 0 {
		t.Fatalf("a sweep took over a delivery still in its claim: %v", wakes)
	}
	f.d.sweepWakeups(t.Context(), time.Now().Add(time.Hour))
	f.d.sweepWakeups(t.Context(), time.Now().Add(2*time.Hour))
	if wakes := queuedFor(t, f.r, "worker", "Look again"); len(wakes) != 1 {
		t.Fatalf("a delivery left claimed was delivered %d times, want once: %v", len(wakes), wakes)
	}
}

func TestOnlyThisComputersCLICanActAsASessionOnItsWakeups(t *testing.T) {
	f, _, _ := eventWaitFixture(t)
	request := dashboardActionRequest{Action: "wakeup", SourceSessionID: "worker", Wakeup: &mcpWakeupInput{List: true}}
	if reply := f.d.doAction(t.Context(), principal{ID: "host:vps", Kind: principalHost, HostID: "vps"}, request); reply.Status != 403 {
		t.Fatalf("a paired host acting as a session here got %d %s", reply.Status, reply.Body)
	}
	if reply := f.d.doAction(t.Context(), principal{ID: "device:phone", Kind: principalDevice}, request); reply.Status != 403 {
		t.Fatalf("a device acting as a session here got %d %s", reply.Status, reply.Body)
	}
	if reply := f.d.doAction(t.Context(), principal{ID: localDashboardPrincipal, Kind: principalPerson}, request); reply.Status != 200 {
		t.Fatalf("the local CLI listing a session's wakeups got %d %s", reply.Status, reply.Body)
	}
}
