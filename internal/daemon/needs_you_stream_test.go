package daemon

import (
	"encoding/json"
	"testing"

	"github.com/zm2231/agenthail/internal/surface"
)

func (f *mcpAnswerFixture) scan(t *testing.T) {
	t.Helper()
	f.d.discoverCatalog(t.Context())
	<-f.d.planScan(t.Context())
	f.d.background.wait()
}

func (f *mcpAnswerFixture) streamedLabel(t *testing.T, id string, after uint64) (string, uint64) {
	t.Helper()
	window, err := f.r.CatalogEventsAfter(after, catalogStreamReplayLimit)
	if err != nil {
		t.Fatal(err)
	}
	listed, err := f.d.listedCatalogEvents(window.Events)
	if err != nil {
		t.Fatal(err)
	}
	label := ""
	for _, event := range listed {
		if event.Type != "session.upserted" || event.EntityID != id {
			continue
		}
		var envelope struct {
			Session dashboardSession `json:"session"`
		}
		if err := json.Unmarshal(event.Payload, &envelope); err != nil {
			t.Fatal(err)
		}
		if envelope.Session.Display != nil {
			label = envelope.Session.Display.Label
		}
	}
	if len(window.Events) > 0 {
		after = window.Events[len(window.Events)-1].Seq
	}
	return label, after
}

func TestTheStreamResendsAWorkersWaitWhenItPassesToThePersonAndWhenThePersonSetsItAside(t *testing.T) {
	f, _ := leadWaitFixture(t)
	workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "Ready", "waitingOn": "Approve the schema change"})
	f.scan(t)
	label, cursor := f.streamedLabel(t, "worker", 0)
	if label != "Waiting on @captain" {
		t.Fatalf("the held wait streamed as %q", label)
	}

	endTurnAs(t, f, f.lead, "lead", "turn-1", map[string]any{"headline": "Ready", "waitingOn": "Pick a layout"})
	f.scan(t)
	if label, cursor = f.streamedLabel(t, "worker", cursor); label != "Needs you" {
		t.Fatalf("with its lead waiting on the person the worker streamed %q", label)
	}

	mustDismiss(t, f.d, dashboardActionRequest{SessionID: "worker"})
	if label, _ = f.streamedLabel(t, "worker", cursor); label != "Set aside" {
		t.Fatalf("right after Not now the worker streamed %q", label)
	}
}

func TestTheStreamResendsAWorkersPromptWhenItsLeadStopsAndStartsHoldingIt(t *testing.T) {
	f, _ := leadWaitFixture(t)
	f.setSession(t, "worker", func(s *surface.Session) {
		s.Status = surface.StatusBusy
		s.WaitingOn = &surface.Waiting{ID: "worker-prompt", Kind: surface.WaitingApproval, Answerable: true}
	})
	f.open(t, "worker", "worker-prompt")
	f.scan(t)
	label, cursor := f.streamedLabel(t, "worker", 0)
	if label != "Waiting on @captain" {
		t.Fatalf("the held prompt streamed as %q", label)
	}

	endTurnAs(t, f, f.lead, "lead", "turn-1", map[string]any{"headline": "Ready", "waitingOn": "Pick a layout"})
	f.scan(t)
	if label, cursor = f.streamedLabel(t, "worker", cursor); label != "Waiting on you" {
		t.Fatalf("with its lead waiting on the person the prompt streamed %q", label)
	}

	endTurnAs(t, f, f.lead, "lead", "turn-2", map[string]any{"headline": "Done"})
	f.scan(t)
	if label, _ = f.streamedLabel(t, "worker", cursor); label != "Waiting on @captain" {
		t.Fatalf("with its lead free again the prompt streamed %q", label)
	}
}
