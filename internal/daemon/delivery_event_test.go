package daemon

import (
	"context"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func stateEvents(d *Daemon, sessionID string) int {
	d.events.mu.Lock()
	defer d.events.mu.Unlock()
	n := 0
	for _, event := range d.events.history {
		if event.Type == "state.changed" && event.EntityID == sessionID {
			n++
		}
	}
	return n
}

func followMessages(t *testing.T, d *Daemon) {
	t.Helper()
	ctx, cancel := context.WithCancel(t.Context())
	follow := d.followMessageChanges(ctx)
	done := make(chan struct{})
	go func() {
		defer close(done)
		follow()
	}()
	t.Cleanup(func() { cancel(); <-done })
}

func toldOnce(t *testing.T, d *Daemon, sessionID string, settle func()) {
	t.Helper()
	before := stateEvents(d, sessionID)
	settle()
	deadline := time.Now().Add(5 * messageAnnounceInterval)
	for stateEvents(d, sessionID) == before && time.Now().Before(deadline) {
		time.Sleep(20 * time.Millisecond)
	}
	time.Sleep(3 * messageAnnounceInterval)
	if got := stateEvents(d, sessionID) - before; got != 1 {
		t.Fatalf("clients were told %d times, want once", got)
	}
}

func claudeDeliveryFixture(t *testing.T) (*Daemon, *registry.Registry, *daemonSurface, surface.Session) {
	t.Helper()
	d, r, fake, target, _ := daemonFixture(t)
	target.Surface, target.RuntimeKind = surface.KindClaude, surface.RuntimeClaudeCLI
	if err := r.RecordObservedSession(target); err != nil {
		t.Fatal(err)
	}
	if err := r.RecordObservedSession(surface.Session{ID: "sender", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI}); err != nil {
		t.Fatal(err)
	}
	return d, r, fake, target
}

func TestADeliveryARunningTurnTookUpTellsClientsOnce(t *testing.T) {
	d, r, fake, target := claudeDeliveryFixture(t)
	intent, err := r.RecordDeliveryIntent(registry.DeliveryIntentInput{SenderSessionID: "sender", TargetSessionID: target.ID, ProviderKey: "user-envelope", Status: registry.DeliveryIntentSent, Evidence: surface.EvidenceTransportAccepted})
	if err != nil {
		t.Fatal(err)
	}
	fake.observations[target.ID] = &surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "turn-running", CompletedTurnID: "turn-before", Reply: &surface.ReplyResult{Done: true}}
	d.observeSession(t.Context(), fake, &target)
	followMessages(t, d)
	toldOnce(t, d, target.ID, func() {
		fake.observations[target.ID] = &surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "turn-next", CompletedTurnID: "turn-running", InputTurnIDs: []string{"user-envelope"}, Reply: &surface.ReplyResult{Done: true}}
		d.observeSession(t.Context(), fake, &target)
	})
	if stored, err := r.DeliveryIntent(intent.ID); err != nil || stored.Status != registry.DeliveryIntentDelivered {
		t.Fatalf("intent=%+v err=%v, want delivered", stored, err)
	}
}

func TestAHeldDeliveryThatExpiresTellsClientsOnce(t *testing.T) {
	d, r, _, target := claudeDeliveryFixture(t)
	intent, err := r.RecordDeliveryIntent(registry.DeliveryIntentInput{SenderSessionID: "sender", TargetSessionID: target.ID, Status: registry.DeliveryIntentSent, Evidence: surface.EvidenceTransportAccepted})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := r.HoldPeerMessage(registry.PeerMessage{MsgID: intent.UUID, TargetSessionID: target.ID}, registry.PeerHeldReason("no-mode-asserted")); err != nil {
		t.Fatal(err)
	}
	followMessages(t, d)
	toldOnce(t, d, target.ID, func() {
		held, err := r.HeldPeerMessages()
		if err != nil || len(held) != 1 {
			t.Fatalf("held=%+v err=%v", held, err)
		}
		if _, err := r.FailUnreportedPeerHold(held[0]); err != nil {
			t.Fatal(err)
		}
	})
	if stored, err := r.DeliveryIntent(intent.ID); err != nil || stored.Status != registry.DeliveryIntentFailed {
		t.Fatalf("intent=%+v err=%v, want failed", stored, err)
	}
}

func TestADeliveryAnotherProcessSentTellsClientsOnce(t *testing.T) {
	d, r, _, target := claudeDeliveryFixture(t)
	intent, err := r.RecordDeliveryIntent(registry.DeliveryIntentInput{SenderSessionID: "sender", TargetSessionID: target.ID, Status: registry.DeliveryIntentSubmitted, Evidence: surface.EvidenceSubmitted})
	if err != nil {
		t.Fatal(err)
	}
	followMessages(t, d)
	toldOnce(t, d, target.ID, func() {
		if _, err := r.MarkDeliveryIntentSent(intent.ID, "turn-taken", surface.EvidenceTransportAccepted); err != nil {
			t.Fatal(err)
		}
	})
}

func TestASteerToARunningTurnTellsClientsOnce(t *testing.T) {
	d, _, fake, _, target := daemonFixture(t)
	fake.caps = surface.Capabilities{Send: true, Steer: true}
	target.Status = surface.StatusBusy
	followMessages(t, d)
	toldOnce(t, d, target.ID, func() {
		receipt, err := d.dispatcher().Steer(t.Context(), fake, &target, "also check the docs", surface.AuthorPerson)
		if err != nil || receipt.DeliveryID == 0 {
			t.Fatalf("receipt=%+v err=%v", receipt, err)
		}
	})
	if len(fake.steered) != 1 {
		t.Fatalf("steered=%v", fake.steered)
	}

}

func TestAQueuedCompactSettlingTellsClientsOnce(t *testing.T) {
	d, r, fake, _, to := daemonFixture(t)
	release := make(chan struct{})
	fake.compactRelease = release
	if _, err := r.QueueCompact(to.ID); err != nil {
		t.Fatal(err)
	}
	fake.observations[to.ID] = &surface.TurnObservation{Status: surface.StatusIdle}
	followMessages(t, d)
	d.scanAndRelay(t.Context())
	for deadline := time.Now().Add(time.Second); fake.compactCalls.Load() != 1 && time.Now().Before(deadline); {
		time.Sleep(time.Millisecond)
	}
	time.Sleep(2 * messageAnnounceInterval)
	toldOnce(t, d, to.ID, func() {
		close(release)
		for deadline := time.Now().Add(time.Second); r.QueueCount(to.ID) != 0 && time.Now().Before(deadline); {
			time.Sleep(time.Millisecond)
		}
	})
	if r.QueueCount(to.ID) != 0 {
		t.Fatalf("pending=%d, want the compact settled", r.QueueCount(to.ID))
	}
}
