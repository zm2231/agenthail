package registry

import (
	"testing"

	"github.com/zm2231/agenthail/internal/surface"
)

func TestAPausedRelayMovesWithItsSessionAndArrivesPaused(t *testing.T) {
	r, id := relayedMoveRegistry(t)
	if err := r.PauseRelayRoute(id); err != nil {
		t.Fatal(err)
	}
	if err := r.CaptureRelayCompletions(moveConversation, "", surface.CompletionBatch{Cursor: "c1", Events: []surface.Completion{{ID: "turn-1", Text: "said while paused"}}}); err != nil {
		t.Fatal(err)
	}
	if reason, err := r.SessionMoveRefusal(moveConversation, true); err != nil || reason != "" {
		t.Fatalf("refusal=%q err=%v; a paused relay skips what it has not forwarded, so it does not hold the move", reason, err)
	}
	carried := carryOf(t, r).Relays
	if len(carried) != 1 || !carried[0].Paused {
		t.Fatalf("carried relays %+v, want the relay marked paused", carried)
	}

	arrival := registryWithHosts(t, arrivalSource)
	const target = "local-target"
	otherSession(t, arrival, target)
	relay := MovedRelay{ID: 7, ToSession: target, Pattern: ".*", Handoff: HandoffTurnFinished, Paused: true}
	arrive(t, arrival, "", MoveCarry{Relays: []MovedRelay{relay}})
	takeArrived(t, arrival, "", MoveCarry{Relays: []MovedRelay{relay}})
	routes, err := arrival.ListRoutes()
	if err != nil || len(routes) != 1 || !routes[0].Paused || !routes[0].Active {
		t.Fatalf("arrived routes=%+v err=%v, want one paused relay", routes, err)
	}
}

func TestAPauseThatLandsAfterAConsumerReadTheRouteStopsItsHop(t *testing.T) {
	r, id := relayedMoveRegistry(t)
	if err := r.CaptureRelayCompletions(moveConversation, "", surface.CompletionBatch{Cursor: "c1", Events: []surface.Completion{{ID: "turn-1", Text: "reply"}}}); err != nil {
		t.Fatal(err)
	}
	routes, err := r.ListRoutes()
	if err != nil {
		t.Fatal(err)
	}
	events, err := r.PendingRelayEvents(routes[0])
	if err != nil || len(events) != 1 {
		t.Fatalf("events=%+v err=%v", events, err)
	}
	if err := r.PauseRelayRoute(id); err != nil {
		t.Fatal(err)
	}
	if _, err := r.ConsumeRelay(routes[0], events[0], "reply", "", ""); err == nil {
		t.Fatal("a relay paused after its route was read still queued a hop")
	}
	if n := r.QueueCount("listener"); n != 0 {
		t.Fatalf("listener has %d queued, want none", n)
	}
}
