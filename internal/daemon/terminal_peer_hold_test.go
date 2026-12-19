package daemon

import (
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func TestAMessageATerminalClaudeHoldsIsShownHeldUntilThePersonApprovesItThere(t *testing.T) {
	d, r, fake, target := claudeDeliveryFixture(t)
	socket := "/tmp/cc-socks/4242.sock"
	if err := r.RecordPeerRelay(socket, "sender", time.Now().Add(-time.Minute)); err != nil {
		t.Fatal(err)
	}
	intent, err := r.RecordDeliveryIntent(registry.DeliveryIntentInput{SenderSessionID: "sender", TargetSessionID: target.ID, ProviderKey: "peer-msg", Status: registry.DeliveryIntentSent, Evidence: surface.EvidenceTransportAccepted})
	if err != nil {
		t.Fatal(err)
	}
	time.Sleep(10 * time.Millisecond)
	held := surface.PeerHold{From: "uds:" + socket, At: time.Now()}
	fake.observations[target.ID] = &surface.TurnObservation{Status: surface.StatusIdle, PeerHolds: []surface.PeerHold{held}}
	d.observeSession(t.Context(), fake, &target)

	stored, err := r.DeliveryIntent(intent.ID)
	if err != nil || stored.Status != registry.DeliveryIntentHeld || !strings.Contains(stored.Failure, "approves it in that session's terminal") {
		t.Fatalf("intent=%+v err=%v, want it held by Claude's cross-session policy, not sent", stored, err)
	}
	ask, found, err := r.DeliveryAskOf(intent.ID)
	if err != nil || !found || !strings.HasSuffix(ask.Ref, ":held") {
		t.Fatalf("ask=%+v found=%v err=%v, want the hold listed as a delivery problem", ask, found, err)
	}

	later, err := r.RecordDeliveryIntent(registry.DeliveryIntentInput{SenderSessionID: "sender", TargetSessionID: target.ID, ProviderKey: "peer-later", Status: registry.DeliveryIntentSent, Evidence: surface.EvidenceTransportAccepted})
	if err != nil {
		t.Fatal(err)
	}
	d.observeSession(t.Context(), fake, &target)
	if stored, err := r.DeliveryIntent(later.ID); err != nil || stored.Status != registry.DeliveryIntentSent {
		t.Fatalf("later=%+v err=%v, want a message sent after the hold left sent", stored, err)
	}

	fake.observations[target.ID] = &surface.TurnObservation{Status: surface.StatusIdle, PeerHolds: []surface.PeerHold{held}, CompletedTurnID: "approved", InputTurnIDs: []string{"peer-msg"}, Reply: &surface.ReplyResult{Done: true}}
	d.observeSession(t.Context(), fake, &target)
	if stored, err := r.DeliveryIntent(intent.ID); err != nil || stored.Status != registry.DeliveryIntentDelivered {
		t.Fatalf("intent=%+v err=%v, want it delivered once the person let it through", stored, err)
	}
}
