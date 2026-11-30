package daemon

import (
	"encoding/json"
	"testing"
	"time"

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
	workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "Ready", "waitingOn": "Approve the schema change", "waitingFor": "person"})
	f.scan(t)
	label, cursor := f.streamedLabel(t, "worker", 0)
	if label != "Waiting on @captain" {
		t.Fatalf("the held wait streamed as %q", label)
	}

	if out, refused := callMCP(t, f.lead, "agenthail_answer", map[string]any{"requestId": "turn:turn-1", "sessionId": "worker", "decision": "escalate", "message": "only you can approve it"}); refused {
		t.Fatalf("the lead could not pass the wait on: %v", out)
	}
	f.d.background.wait()
	f.scan(t)
	if label, cursor = f.streamedLabel(t, "worker", cursor); label != "Needs you" {
		t.Fatalf("with its wait passed on the worker streamed %q", label)
	}

	mustDismiss(t, f.d, dashboardActionRequest{SessionID: "worker"})
	if label, _ = f.streamedLabel(t, "worker", cursor); label != "Set aside" {
		t.Fatalf("right after Not now the worker streamed %q", label)
	}
}

func TestTheStreamResendsAWorkersPromptWhenItsLeadIsArchivedAndBack(t *testing.T) {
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
	if label, cursor = f.streamedLabel(t, "worker", cursor); label != "" && label != "Waiting on @captain" {
		t.Fatalf("with its lead waiting on the person the prompt streamed %q", label)
	}

	if err := f.r.ArchiveSession("lead", time.Now()); err != nil {
		t.Fatal(err)
	}
	f.scan(t)
	if label, cursor = f.streamedLabel(t, "worker", cursor); label != "Waiting on you" {
		t.Fatalf("with its lead archived the prompt streamed %q", label)
	}

	if _, err := f.r.UnarchiveSession("lead"); err != nil {
		t.Fatal(err)
	}
	f.scan(t)
	if label, _ = f.streamedLabel(t, "worker", cursor); label != "Waiting on @captain" {
		t.Fatalf("with its lead back the prompt streamed %q", label)
	}
}

func TestTheStreamResendsAWorkersWaitWhenTheSessionThatStartedItIsRenamed(t *testing.T) {
	f := newMCPAnswerFixture(t)
	rename := func(alias string) {
		t.Helper()
		person := principal{ID: localDashboardPrincipal, Kind: principalPerson}
		if reply := f.d.doAction(t.Context(), person, dashboardActionRequest{Action: "alias", SessionID: "lead", Alias: alias}); reply.Status != 200 {
			t.Fatalf("alias status=%d %s", reply.Status, reply.Body)
		}
	}
	rename("boss")
	workerTurn(t, f, f.worker, "turn-1", map[string]any{"headline": "Ready", "waitingOn": "Approve the schema change"})
	f.scan(t)
	label, cursor := f.streamedLabel(t, "worker", 0)
	if label != "Waiting on @boss" {
		t.Fatalf("the held wait streamed as %q", label)
	}

	rename("chief")
	f.scan(t)
	if label, _ = f.streamedLabel(t, "worker", cursor); label != "Waiting on @chief" {
		t.Fatalf("after the session that started it was renamed the worker streamed %q", label)
	}
}

func TestTheStreamResendsAWorkersPromptWhenItsLeadIsRenamed(t *testing.T) {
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

	person := principal{ID: localDashboardPrincipal, Kind: principalPerson}
	if reply := f.d.doAction(t.Context(), person, dashboardActionRequest{Action: "coordinator-set", SessionID: "lead", Name: "skipper", Replace: true}); reply.Status != 200 {
		t.Fatalf("coordinator-set status=%d %s", reply.Status, reply.Body)
	}
	f.scan(t)
	if label, _ = f.streamedLabel(t, "worker", cursor); label != "Waiting on @skipper" {
		t.Fatalf("after its lead was renamed the prompt streamed %q", label)
	}
}
