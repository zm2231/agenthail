package daemon

import (
	"context"
	"encoding/json"
	"net/http"
	"os"
	"slices"
	"sync"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/claudehost"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface/claudesurface/claudetest"
	"github.com/zm2231/agenthail/internal/testkit"
)

func TestAPairedHostsProjectMoveHeldForAnArrivingLeadAppliesWhenTheMoveEnds(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	t.Setenv("CLAUDE_CONFIG_DIR", "")
	claudetest.New(t)
	source, target := newMoveNode(t), newMoveNode(t)
	_, toSource := moveBothWays(t, source, target)
	const (
		conversation = "6f1c9d2e-0b0a-4a51-9f3e-6f9a1d2c3b4f"
		formerKey    = "repo:example.com/acme/old-widget"
		leadKey      = "repo:example.com/acme/widget"
	)
	manifest, _ := json.Marshal(map[string]any{"conversation": conversation, "alias": "widget-lead", "coordinator": registry.MovedCoordinator{ProjectID: leadKey, Name: "widget-lead", Surface: "claude"}})
	if _, err := target.reg.PrepareMoveIn("move-lead", conversation, toSource.ID, manifest); err != nil {
		t.Fatal(err)
	}
	moved := func() bool {
		moves, err := target.reg.ProjectMoves()
		return err == nil && slices.ContainsFunc(moves, func(m registry.ProjectMove) bool { return m.From == formerKey && m.To == leadKey })
	}

	move := registry.ProjectMove{From: formerKey, To: leadKey, ChangedAt: time.Now().UTC().Truncate(time.Millisecond), OriginHost: toSource.ID}
	if _, err := target.daemon.adoptProjectMoves([]registry.ProjectMove{move}); err != nil {
		t.Fatal(err)
	}
	if moved() {
		t.Fatal("the project moved onto the key of a lead still arriving")
	}
	if _, err := target.reg.AbortMoveIn("move-lead", conversation, toSource.ID); err != nil {
		t.Fatal(err)
	}
	testkit.Eventually(t, "the held project move to apply once the move ended", 10*time.Second, moved)
	if refusals, err := target.reg.ProjectMoveRefusals(); err != nil || len(refusals) != 0 {
		t.Fatalf("the held move was recorded as refused: %+v err=%v", refusals, err)
	}
}

// leaveForGood ends a session on the host that runs it, with nothing left to
// resume, and waits until peer has heard. It runs off the test's goroutine.
func leaveForGood(t *testing.T, owner, peer *moveNode, session string) {
	if err := claudehost.NewClient(owner.host.Home).Close(context.Background(), session); err != nil {
		t.Errorf("end %s: %s", session, err)
		return
	}
	if err := os.Remove(claudeTranscriptIn(t, owner.host.Home, session)); err != nil {
		t.Error(err)
		return
	}
	for deadline := time.Now().Add(15 * time.Second); time.Now().Before(deadline); time.Sleep(10 * time.Millisecond) {
		owner.daemon.discoverCatalog(context.Background())
		if _, listed, err := peer.reg.CatalogProjection(session); err != nil {
			t.Error(err)
			return
		} else if !listed {
			return
		}
	}
	t.Errorf("the paired host still lists %s, which its own host ended", session)
}

func TestAPairedHostsArchivedOrUnreachableSessionStillTakesAMovedRelay(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	t.Setenv("CLAUDE_CONFIG_DIR", "")
	claudetest.New(t)
	source, target := newMoveNode(t), newMoveNode(t)
	target.daemon.federation.downGrace = 0
	_, toSource := moveBothWays(t, source, target)
	listener := startMovable(t, source).ID
	mirroredOn(t, target, source, toSource.ID, listener)
	relay := registry.MovedRelay{ID: 1, ToSession: listener, ToHost: toSource.ID, Pattern: ".*", Handoff: registry.HandoffTurnFinished}
	takes := func(when string) {
		t.Helper()
		if err := target.reg.CheckMovedRelays("moving", mustHostID(t, target.federationNode), []registry.MovedRelay{relay}); err != nil {
			t.Fatalf("a relay to a session %s: %v", when, err)
		}
	}

	if err := claudehost.NewClient(source.host.Home).Close(context.Background(), listener); err != nil {
		t.Fatal(err)
	}
	if err := source.reg.ArchiveSession(listener, time.Now()); err != nil {
		t.Fatal(err)
	}
	passes(source)
	if listing, err := source.reg.CatalogListingForEntities([]string{listener}); err != nil || !listing.Retired[listener] {
		t.Fatalf("the archived session did not retire on its host: %+v err=%v", listing.Retired, err)
	}
	snapshots := source.gate.snapshotsServed.Load()
	source.gate.endStreams()
	testkit.Eventually(t, "the paired host to read its peer again", 15*time.Second, func() bool {
		return source.gate.snapshotsServed.Load() > snapshots && target.daemon.hostConnected(toSource.ID)
	})
	takes("archived on its host")

	source.gate.proxyDown.Store(true)
	t.Cleanup(func() { source.gate.proxyDown.Store(false) })
	source.gate.endStreams()
	testkit.Eventually(t, "the paired host to find its peer unreachable", 15*time.Second, func() bool { return !target.daemon.hostConnected(toSource.ID) })
	takes("whose host is unreachable")
}

func TestAMoveNamesTheRelayItCouldNotTakeOverBecauseItsTargetLeft(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	t.Setenv("CLAUDE_CONFIG_DIR", "")
	claudetest.New(t)
	source, target := newMoveNode(t), newMoveNode(t)
	var listener string
	var leave sync.Once
	next := target.handler
	target.handler = http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/api/v1/session-move/transfer" {
			leave.Do(func() { leaveForGood(t, source, target, listener) })
		}
		next.ServeHTTP(w, r)
	})
	_, toSource := moveBothWays(t, source, target)
	session := startMovable(t, source)
	listener = startMovable(t, source).ID
	mirroredOn(t, target, source, toSource.ID, listener)
	relay := relayFrom(t, source, session, listener)

	result, err := source.daemon.moveSession(context.Background(), sessionMoveRequest{SessionID: session.ID, Host: "server"})
	if err != nil {
		t.Fatal(err)
	}
	if len(result.DroppedRelays) != 1 || result.DroppedRelays[0].RelayID != relay || result.DroppedRelays[0].ToSession != listener {
		t.Fatalf("the move answered dropped relays %+v, want relay #%d to %s", result.DroppedRelays, relay, listener)
	}
	if routes := routesFrom(t, target, session.ID); len(routes) != 0 {
		t.Fatalf("the target took over %+v", routes)
	}
}
