package registry

import (
	"testing"
	"time"
)

func queuedFor(t *testing.T, r *Registry, session string) []string {
	t.Helper()
	rows, err := r.ListQueue(true, nil)
	if err != nil {
		t.Fatal(err)
	}
	var messages []string
	for _, row := range rows {
		if row.SessionID == session {
			messages = append(messages, row.Message)
		}
	}
	return messages
}

func TestAnEventWaitWakesOnceAndNeverAfterALaterTurnDroppedIt(t *testing.T) {
	r := coordinatorRegistry(t, "worker")
	now := time.Now()
	wait := func(at time.Time) TurnEnd {
		t.Helper()
		if err := r.OpenTurn("worker", at); err != nil {
			t.Fatal(err)
		}
		end, err := r.EndTurn(TurnEnd{SessionID: "worker", Headline: "Ready", Source: TurnSourceTool, Event: &WaitEvent{Kind: WaitEventPR, Label: "PR #7", Deadline: at.Add(time.Hour)}}, "", at.Add(time.Second))
		if err != nil {
			t.Fatal(err)
		}
		return end
	}

	dropped := wait(now)
	if err := r.OpenTurn("worker", now.Add(time.Minute)); err != nil {
		t.Fatal(err)
	}
	if fired, err := r.FireEventWait("worker", dropped.StartedAt, now.Add(2*time.Minute), "merged", "event-wait:dropped"); err != nil || fired {
		t.Fatalf("a wait a later turn dropped fired %v, %v", fired, err)
	}
	if queued := queuedFor(t, r, "worker"); len(queued) != 0 {
		t.Fatalf("a dropped wait queued %q", queued)
	}

	standing := wait(now.Add(3 * time.Minute))
	for range 2 {
		if _, err := r.FireEventWait("worker", standing.StartedAt, now.Add(4*time.Minute), "merged", "event-wait:standing"); err != nil {
			t.Fatal(err)
		}
	}
	if queued := queuedFor(t, r, "worker"); len(queued) != 1 || queued[0] != "merged" {
		t.Fatalf("a standing wait queued %q, want one wake", queued)
	}
	if waits, err := r.EventWaits(); err != nil || len(waits) != 0 {
		t.Fatalf("a fired wait still stands: %+v, %v", waits, err)
	}
}
