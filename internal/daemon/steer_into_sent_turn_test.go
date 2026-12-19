package daemon

import (
	"testing"

	"github.com/zm2231/agenthail/internal/deliverypolicy"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func sentTurnFixture(t *testing.T) (*Daemon, *registry.Registry, *turnSteerSurface, surface.Session, int64) {
	t.Helper()
	d, r, base, from, to := daemonFixture(t)
	base.turnID, base.rejectBusy, base.caps.Steer = "turn-1", true, true
	adapter := &turnSteerSurface{daemonSurface: base, turnID: "turn-1"}
	d.Surfaces = []surface.Surface{adapter}
	ctx := surface.WithSourceSessionID(t.Context(), from.ID)
	sent, err := d.dispatcher().Deliver(ctx, adapter, &to, "count to forty", "")
	if err != nil || sent.TurnID != "turn-1" {
		t.Fatalf("send = %+v, %v", sent, err)
	}
	to.Status = surface.StatusBusy
	if err := r.RecordObservedSession(to); err != nil {
		t.Fatal(err)
	}
	base.observations[to.ID] = &surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "turn-1"}
	return d, r, adapter, to, sent.DeliveryID
}

func runtimeErrors(t *testing.T, d *Daemon, sessionID string) []pastSend {
	t.Helper()
	var errors []pastSend
	for _, item := range sessionHistory(t, d, sessionID) {
		if item.Kind == "runtime-error" || item.Kind == "ack-error" {
			errors = append(errors, item)
		}
	}
	return errors
}

func TestSteerIntoATurnASendStartedIsReportedAsSteeredAndSettlesWithTheTurn(t *testing.T) {
	d, r, adapter, to, sendID := sentTurnFixture(t)
	ctx := surface.WithSourceSessionID(t.Context(), "from")
	receipt, err := d.dispatcher().Steer(ctx, adapter, &to, "also end with STEERPROBE", "")
	if err != nil {
		t.Fatal(err)
	}
	if receipt.Evidence != surface.EvidenceDelivered || receipt.Status != string(registry.DeliveryIntentSent) || receipt.TurnID != "turn-1" {
		t.Fatalf("steer receipt = %+v, want it steered into turn-1", receipt)
	}
	if errs := runtimeErrors(t, d, to.ID); len(errs) != 0 {
		t.Fatalf("steer recorded errors %+v", errs)
	}
	steer, err := r.DeliveryIntent(receipt.DeliveryID)
	if err != nil {
		t.Fatal(err)
	}
	if steer.ID == sendID || steer.Status != registry.DeliveryIntentSent || steer.ProviderKey != steer.UUID {
		t.Fatalf("steer intent = %+v, want its own sent row keyed by its message id", steer)
	}

	adapter.observations[to.ID] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "turn-1", InputTurnIDs: []string{"turn-1", steer.UUID}, Reply: &surface.ReplyResult{Done: true, Text: "... forty. STEERPROBE"}}
	d.observeSession(t.Context(), adapter, &to)
	for _, id := range []int64{sendID, steer.ID} {
		intent, err := r.DeliveryIntent(id)
		if err != nil {
			t.Fatal(err)
		}
		if intent.Status != registry.DeliveryIntentDelivered {
			t.Errorf("intent %d after turn-1 ended = %s, want delivered", id, intent.Status)
		}
	}
	answered := historyKind(t, sessionHistory(t, d, to.ID), "control-accepted")
	if answered.CompletionID != "turn-1" {
		t.Fatalf("steer history after turn-1 ended = %+v", answered)
	}
}

func TestQueuedSteerIntoATurnASendStartedIsDeliveredOnce(t *testing.T) {
	d, r, adapter, to, _ := sentTurnFixture(t)
	queueID, steerID, err := r.QueueDeliveryWithIntent(to.ID, "also end with STEERPROBE", "", surface.SendOptions{SourceSessionID: "from", BusyDelivery: string(deliverypolicy.Steer)})
	if err != nil {
		t.Fatal(err)
	}
	d.drainMessageQueue(t.Context(), adapter, &to)
	if errs := runtimeErrors(t, d, to.ID); len(errs) != 0 {
		t.Fatalf("queued steer recorded errors %+v", errs)
	}
	if len(adapter.steered) != 1 {
		t.Fatalf("steered %v, want the queued message once", adapter.steered)
	}
	item, err := r.QueueItem(queueID, nil)
	if err != nil {
		t.Fatal(err)
	}
	if item.Status != "delivered" {
		t.Fatalf("queue item = %+v, want delivered", item)
	}
	steer, err := r.DeliveryIntent(steerID)
	if err != nil {
		t.Fatal(err)
	}
	if steer.Status != registry.DeliveryIntentSent || steer.ProviderKey != steer.UUID {
		t.Fatalf("queued steer intent = %+v, want sent and keyed by its message id", steer)
	}
}
