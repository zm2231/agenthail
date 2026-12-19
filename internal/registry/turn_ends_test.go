package registry

import (
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
)

func currentHeadline(t *testing.T, r *Registry, id string) string {
	t.Helper()
	ends, err := r.CurrentTurnEnds()
	if err != nil {
		t.Fatal(err)
	}
	return ends[id].Headline
}

func TestATurnsLastEndStandsUntilTheNextTurn(t *testing.T) {
	r := coordinatorRegistry(t, "worker")
	now := time.Now()
	if err := r.OpenTurn("worker", now); err != nil {
		t.Fatal(err)
	}
	if err := r.OpenTurn("worker", now); err != nil {
		t.Fatal("a second copy of the start hook failed:", err)
	}
	end := TurnEnd{SessionID: "worker", Headline: "Deploy?", Source: "tool"}
	first := end
	first.Headline = "Deploy soon"
	if _, err := r.EndTurn(first, "", now.Add(500*time.Millisecond)); err != nil {
		t.Fatal(err)
	}
	if _, err := r.EndTurn(end, "", now.Add(time.Second)); err != nil {
		t.Fatal("a second end in one turn was refused:", err)
	}
	if got := currentHeadline(t, r, "worker"); got != "Deploy?" {
		t.Fatalf("the second end of the turn did not replace the first: %q", got)
	}
	if err := r.BindTurnCompletion("worker", "reply-1", time.Time{}, 0); err != nil {
		t.Fatal(err)
	}
	bound, found, err := r.CompletedTurnEnd("worker", "reply-1")
	if err != nil || !found || bound.Headline != "Deploy?" {
		t.Fatalf("completion bound %+v found=%v err=%v", bound, found, err)
	}
	if err := r.SaveRuntimeState("worker", surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "reply-1"}); err != nil {
		t.Fatal(err)
	}
	if got := currentHeadline(t, r, "worker"); got != "Deploy?" {
		t.Fatalf("the end did not stand after its turn completed: %q", got)
	}

	if err := r.OpenTurn("worker", now.Add(time.Minute)); err != nil {
		t.Fatal(err)
	}
	if got := currentHeadline(t, r, "worker"); got != "" {
		t.Fatalf("the next turn started and the old end still stands: %q", got)
	}
	if _, err := r.EndTurn(TurnEnd{SessionID: "worker", Headline: "Deployed", Source: "tool"}, "", now.Add(2*time.Minute)); err != nil {
		t.Fatal(err)
	}
	if got := currentHeadline(t, r, "worker"); got != "Deployed" {
		t.Fatalf("current end %q", got)
	}
}

func TestWithoutAStartHookANewTurnIsToldByItsCompletionOrItsRuntimeTurn(t *testing.T) {
	r := coordinatorRegistry(t, "thread")
	now := time.Now()
	end := TurnEnd{SessionID: "thread", Headline: "one", Source: "tool"}
	if _, err := r.EndTurn(end, "turn-1", now); err != nil {
		t.Fatal(err)
	}
	end.Headline = "one again"
	if _, err := r.EndTurn(end, "turn-1", now.Add(time.Second)); err != nil {
		t.Fatal("a second end of turn-1 was refused:", err)
	}
	if got := currentHeadline(t, r, "thread"); got != "one again" {
		t.Fatalf("the second end of turn-1 did not replace the first: %q", got)
	}
	end.Headline = "two"
	if _, err := r.EndTurn(end, "turn-2", now.Add(2*time.Second)); err != nil {
		t.Fatal("a different runtime turn was refused:", err)
	}
	if err := r.BindTurnCompletion("thread", "turn-2", time.Time{}, 0); err != nil {
		t.Fatal(err)
	}
	end.Headline = "three"
	if _, err := r.EndTurn(end, "", now.Add(3*time.Second)); err != nil {
		t.Fatal("a turn after a completion was refused:", err)
	}
	if err := r.SaveRuntimeState("thread", surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "turn-9"}); err != nil {
		t.Fatal(err)
	}
	if err := r.BindTurnCompletion("thread", "turn-8", time.Time{}, 0); err != nil {
		t.Fatal(err)
	}
	if got := currentHeadline(t, r, "thread"); got != "" {
		t.Fatalf("a later completion left %q standing", got)
	}
}

func TestAWaitRewordedEveryTurnIsCarriedOnUntilItNamesSomeoneElse(t *testing.T) {
	r := coordinatorRegistry(t, "worker")
	now := time.Now()
	for i, step := range []struct{ reply, waitingOn, waitingFor, origin string }{
		{"reply-1", "the ladder run is done", WaitForLead, "reply-1"},
		{"reply-2", "the ladder run and its replay are done", WaitForLead, "reply-1"},
		{"reply-3", "forge is yours", WaitForLead, "reply-1"},
		{"reply-4", "forge is yours", "boss", "reply-4"},
	} {
		at := now.Add(time.Duration(i) * time.Minute)
		if err := r.OpenTurn("worker", at); err != nil {
			t.Fatal(err)
		}
		wait := TurnEnd{SessionID: "worker", Headline: "Holding", Source: TurnSourceTool, WaitingOn: step.waitingOn, WaitingFor: step.waitingFor}
		if _, err := r.EndTurn(wait, "", at.Add(time.Second)); err != nil {
			t.Fatal(err)
		}
		if err := r.BindTurnCompletion("worker", step.reply, time.Time{}, 0); err != nil {
			t.Fatal(err)
		}
		end, found, err := r.CompletedTurnEnd("worker", step.reply)
		if err != nil || !found || end.WaitOrigin != step.origin {
			t.Fatalf("%s carries the wait of %q, want %q (found=%v err=%v)", step.reply, end.WaitOrigin, step.origin, found, err)
		}
	}
}
