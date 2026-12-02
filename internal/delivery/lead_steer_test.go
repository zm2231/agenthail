package delivery

import (
	"context"
	"fmt"
	"testing"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/registry/registrytest"
	"github.com/zm2231/agenthail/internal/surface"
)

func busySession(t *testing.T, r *registry.Registry, id string) *surface.Session {
	t.Helper()
	session := &surface.Session{ID: id, Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusBusy}
	if err := r.RecordObservedSession(*session); err != nil {
		t.Fatal(err)
	}
	return session
}

func TestAMessageToABusyLeadSteersItsTurnWhateverTheBusyDeliveryDefault(t *testing.T) {
	r, err := registry.Open(registrytest.Path(t))
	if err != nil {
		t.Fatal(err)
	}
	defer r.Close()
	starter, coordinator, other := busySession(t, r, "starter"), busySession(t, r, "coordinator"), busySession(t, r, "other")
	busySession(t, r, "worker")
	if err := r.RecordSessionOrigin(registry.OriginOf("worker", "starter")); err != nil {
		t.Fatal(err)
	}
	if _, err := r.SetCoordinator(registry.CoordinatorSpec{ProjectID: "project-work", ProjectRoot: "/work", Name: "work-lead", Surface: "codex", Cwd: "/work"}, registry.CoordinatorChange{SessionID: "coordinator"}); err != nil {
		t.Fatal(err)
	}
	for _, sender := range []string{"worker", surface.PersonSessionID, "other"} {
		for _, lead := range []*surface.Session{starter, coordinator} {
			adapter := &fakeSurface{result: &surface.SendResult{Accepted: false}, capabilities: surface.Capabilities{Steer: true}}
			receipt, err := (Dispatcher{Registry: r}).DeliverWithOptions(context.Background(), adapter, lead, "report", "", surface.SendOptions{SourceSessionID: sender})
			if err != nil || receipt.Evidence != surface.EvidenceDelivered || len(adapter.steered) != 1 {
				t.Fatalf("%s to %s: receipt=%+v err=%v steered=%v; a lead takes every message at once", sender, lead.ID, receipt, err, adapter.steered)
			}
		}
	}

	adapter := &fakeSurface{result: &surface.SendResult{Accepted: false}, capabilities: surface.Capabilities{Steer: true}}
	receipt, err := (Dispatcher{Registry: r}).DeliverWithOptions(context.Background(), adapter, other, "report", "", surface.SendOptions{SourceSessionID: "worker"})
	if err != nil || receipt.Evidence != surface.EvidenceQueued || len(adapter.steered) != 0 {
		t.Fatalf("receipt=%+v err=%v; a session that leads no one keeps the queue default", receipt, err)
	}
	receipt, err = (Dispatcher{Registry: r}).DeliverWithOptions(context.Background(), adapter, starter, "later", "", surface.SendOptions{SourceSessionID: "worker", BusyDelivery: "queue"})
	if err != nil || receipt.Evidence != surface.EvidenceQueued || len(adapter.steered) != 0 {
		t.Fatalf("receipt=%+v err=%v; a sender that asks to queue is queued", receipt, err)
	}
}

func TestAMessageQueuedBehindALeadsPromptSteersItsNextTurn(t *testing.T) {
	r, err := registry.Open(registrytest.Path(t))
	if err != nil {
		t.Fatal(err)
	}
	defer r.Close()
	lead := busySession(t, r, "starter")
	busySession(t, r, "worker")
	if err := r.RecordSessionOrigin(registry.OriginOf("worker", "starter")); err != nil {
		t.Fatal(err)
	}
	adapter := &fakeSurface{result: &surface.SendResult{Accepted: false}, capabilities: surface.Capabilities{Steer: true}, observe: &surface.TurnObservation{Status: surface.StatusBusy, WaitingOn: &surface.Waiting{Kind: surface.WaitingApproval}}}
	receipt, err := (Dispatcher{Registry: r}).DeliverWithOptions(context.Background(), adapter, lead, "report", "", surface.SendOptions{SourceSessionID: "worker"})
	if err != nil || receipt.Evidence != surface.EvidenceQueued {
		t.Fatalf("receipt=%+v err=%v; a prompt holds the turn", receipt, err)
	}
	item, err := r.QueueItem(receipt.QueueID, nil)
	if err != nil || item.BusyDelivery != "steer" {
		t.Fatalf("item=%+v err=%v; the queued message steers once the prompt is answered", item, err)
	}
}

func TestAMessageHeldForALeadStillSteersTheTurnItFindsWhenItIsDelivered(t *testing.T) {
	r, err := registry.Open(registrytest.Path(t))
	if err != nil {
		t.Fatal(err)
	}
	defer r.Close()
	lead := busySession(t, r, "starter")
	busySession(t, r, "worker")
	if err := r.RecordSessionOrigin(registry.OriginOf("worker", "starter")); err != nil {
		t.Fatal(err)
	}
	held := surface.DeliveryUnavailable(fmt.Errorf("%w: the session is moving", surface.ErrDeliveryHeld))
	for _, sender := range []struct {
		options surface.SendOptions
		want    string
	}{
		{surface.SendOptions{SourceSessionID: "worker"}, "steer"},
		{surface.SendOptions{SourceSessionID: "worker", BusyDelivery: "queue"}, "queue"},
	} {
		adapter := heldSurface{&fakeSurface{err: held, capabilities: surface.Capabilities{Steer: true}}}
		receipt, err := (Dispatcher{Registry: r}).DeliverWithOptions(context.Background(), adapter, lead, "report", "", sender.options)
		if err != nil || receipt.Evidence != surface.EvidenceQueued {
			t.Fatalf("receipt=%+v err=%v; a held session queues", receipt, err)
		}
		item, err := r.QueueItem(receipt.QueueID, nil)
		if err != nil || item.BusyDelivery != sender.want {
			t.Fatalf("item=%+v err=%v, want %s; a lead's held message steers wherever it is delivered unless its sender asked to queue", item, err, sender.want)
		}
	}
}
