package daemon

import (
	"context"
	"encoding/json"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
)

func (f *mcpAnswerFixture) streamedRows(t *testing.T, id string, after uint64) []dashboardSession {
	t.Helper()
	window, err := f.r.CatalogEventsAfter(after, catalogStreamReplayLimit)
	if err != nil {
		t.Fatal(err)
	}
	listed, err := f.d.listedCatalogEvents(window.Events)
	if err != nil {
		t.Fatal(err)
	}
	var rows []dashboardSession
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
		rows = append(rows, envelope.Session)
	}
	return rows
}

func (f *mcpAnswerFixture) cursor(t *testing.T) uint64 {
	t.Helper()
	_, latest, err := f.r.CatalogState()
	if err != nil {
		t.Fatal(err)
	}
	return latest
}

func streamedWait(row dashboardSession) bool {
	return row.TurnState != nil && row.TurnState.State == turnWaitingPerson || row.Attention != nil && row.Attention.Kind == attentionTurn
}

func (f *mcpAnswerFixture) waitOnThePerson(t *testing.T) uint64 {
	t.Helper()
	endTurnAs(t, f, f.lead, "lead", "turn-1", map[string]any{"headline": "Ready", "waitingOn": "Pick a layout"})
	f.scan(t)
	rows := f.streamedRows(t, "lead", 0)
	if len(rows) == 0 || !streamedWait(rows[len(rows)-1]) {
		t.Fatalf("the wait on the person never streamed: %+v", rows)
	}
	return f.cursor(t)
}

func TestTheStreamSendsNoWaitOnceTheReplyOpensTheNextTurn(t *testing.T) {
	f := newMCPAnswerFixture(t)
	cursor := f.waitOnThePerson(t)

	observed := f.surface.sessions["lead"]
	f.surface.observations["lead"] = &surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "turn-2"}
	f.d.observeSession(t.Context(), f.surface, &observed)
	f.d.background.wait()
	f.d.publishCatalogPresence()

	for _, row := range f.streamedRows(t, "lead", cursor) {
		if streamedWait(row) {
			t.Fatalf("after the reply opened the next turn the stream sent the old wait: turnState=%+v attention=%+v", row.TurnState, row.Attention)
		}
	}
}

func TestADiscoveryPassSendsNoWaitTheReplyClearedWhileItRan(t *testing.T) {
	f := newMCPAnswerFixture(t)
	cursor := f.waitOnThePerson(t)

	var armed atomic.Bool
	armed.Store(true)
	f.d.catalogSelected = func(id string) {
		if id != "lead" || !armed.CompareAndSwap(true, false) {
			return
		}
		if err := f.r.OpenTurn("lead", time.Now()); err != nil {
			t.Error(err)
		}
		f.d.publishCatalogPresence()
	}
	f.d.discoverCatalog(t.Context())
	if armed.Load() {
		t.Fatal("the discovery pass did not publish the session")
	}

	rows := f.streamedRows(t, "lead", cursor)
	if len(rows) == 0 {
		t.Fatal("the cleared row never streamed")
	}
	for _, row := range rows {
		if streamedWait(row) {
			t.Fatalf("a pass that read the view before the reply streamed the old wait after it: turnState=%+v attention=%+v", row.TurnState, row.Attention)
		}
	}
}

func TestATurnTheSessionsOwnHookOpensClearsTheStreamedWaitWithoutAScan(t *testing.T) {
	f := newMCPAnswerFixture(t)
	cursor := f.waitOnThePerson(t)
	f.d.syncLeads()
	watching := make(chan struct{})
	var once sync.Once
	f.d.catalogStatusPassed = func() { once.Do(func() { close(watching) }) }
	ctx, cancel := context.WithCancel(t.Context())
	done := make(chan struct{})
	go func() {
		defer close(done)
		f.d.runCatalogStatus(ctx)
	}()
	t.Cleanup(func() {
		cancel()
		<-done
	})

	select {
	case <-watching:
	case <-time.After(10 * time.Second):
		t.Fatal("the status loop never ran")
	}
	if err := f.r.OpenTurn("lead", time.Now()); err != nil {
		t.Fatal(err)
	}
	deadline := time.Now().Add(10 * time.Second)
	for {
		rows := f.streamedRows(t, "lead", cursor)
		if len(rows) > 0 && !streamedWait(rows[len(rows)-1]) {
			return
		}
		if time.Now().After(deadline) {
			t.Fatalf("the row kept the wait after the session opened its next turn: %+v", rows)
		}
		time.Sleep(20 * time.Millisecond)
	}
}
