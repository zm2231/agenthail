package daemon

import (
	"context"
	"encoding/json"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func TestPresentationMirrorsQualifyMembersAndReformatStatus(t *testing.T) {
	d, store, _, _, _ := daemonFixture(t)
	hostID := "h0123456789ab"
	if _, err := store.AddHost(registry.PairedHost{ID: hostID, Name: "peer", Endpoint: "https://peer.example", Address: "100.64.0.2", Token: "synthetic"}); err != nil {
		t.Fatal(err)
	}
	for _, id := range []string{"root", "child"} {
		session := surface.Session{ID: id, Name: id, Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusIdle}
		row := dashboardSession{ID: id, Name: id, Surface: session.Surface, Status: session.Status, Host: &dashboardHost{ID: hostID, Name: "peer", State: "connected"}, UnavailableReason: "workspace missing", Display: &daemonapi.SessionDisplay{Label: "Peer text"}}
		if id == "child" {
			session.Subagent = &surface.Subagent{ParentID: "root", RootID: "root"}
			row.Subagent = session.Subagent
			row.WaitingOn = &surface.Waiting{ID: "request", Answerable: true}
		}
		raw, _ := json.Marshal(row)
		if _, _, err := store.ApplyHostCatalogRow(hostID, registry.HostCatalogRow{Session: session, EntityID: hostID + "::" + id, Projection: raw, Project: json.RawMessage(`null`), Checkout: json.RawMessage(`{}`), ObservedAt: time.Now(), UnavailableReason: row.UnavailableReason}); err != nil {
			t.Fatal(err)
		}
	}
	state, err := d.readSessionView(context.Background(), sessionViewRequest{Scope: "current", Limit: 200})
	if err != nil {
		t.Fatal(err)
	}
	if state.View.Counts["current"] != (SessionViewCount{1, 1}) || len(state.View.Families) != 1 || state.View.Families[0].RootID != hostID+"::root" || state.View.Families[0].Members[1].ID != hostID+"::child" {
		t.Fatalf("view=%+v", state.View)
	}
	member, err := d.readSessionView(context.Background(), sessionViewRequest{Scope: "current", Limit: 200, Revision: state.View.Revision, IDs: []string{hostID + "::child"}})
	if err != nil || len(member.Sessions) != 1 || member.Sessions[0].Display.Label != "Waiting on you" || member.Sessions[0].Subagent.ParentID != hostID+"::root" {
		t.Fatalf("member=%+v err=%v", member, err)
	}
}

func TestPresentationMirrorKeepsTheOwnersRegistrationTime(t *testing.T) {
	d, store, _, _, _ := daemonFixture(t)
	hostID := "h0123456789ab"
	if _, err := store.AddHost(registry.PairedHost{ID: hostID, Name: "peer", Endpoint: "https://peer.example", Address: "100.64.0.2", Token: "synthetic"}); err != nil {
		t.Fatal(err)
	}
	owner := time.Date(2026, 10, 1, 9, 30, 0, 0, time.UTC)
	session := surface.Session{ID: "remote", Name: "remote", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusBusy}
	publish := func(registered time.Time) time.Time {
		t.Helper()
		row := dashboardSession{ID: hostID + "::remote", Name: "remote", Surface: session.Surface, Status: session.Status, RegisteredAt: registered}
		if err := d.applyMirroredProjection(hostID, session, row, json.RawMessage(`null`), json.RawMessage(`{}`)); err != nil {
			t.Fatal(err)
		}
		state, err := d.readSessionView(context.Background(), sessionViewRequest{Scope: "all", Limit: 200})
		if err != nil || len(state.Sessions) != 1 {
			t.Fatalf("state=%+v err=%v", state, err)
		}
		return state.Sessions[0].RegisteredAt
	}
	if got := publish(owner); !got.Equal(owner) {
		t.Fatalf("mirror registered at %v, owner registered at %v", got, owner)
	}
	if got := publish(time.Time{}); !got.Equal(owner) {
		t.Fatalf("a row without the owner's time replaced it with %v", got)
	}
}

func TestPresentationOldIdleLimitIsCurrentAndPinned(t *testing.T) {
	d, store, _, _, _ := daemonFixture(t)
	row := dashboardSession{ID: "limited", Name: "Limited", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Status: surface.StatusIdle, UsageLimit: &surface.UsageLimit{}}
	raw, _ := json.Marshal(row)
	if _, _, err := store.RecordCatalogSession(registry.CatalogSessionState{Session: surface.Session{ID: row.ID, Name: row.Name, Surface: row.Surface, RuntimeKind: row.RuntimeKind, Status: row.Status, UsageLimit: row.UsageLimit}, Project: json.RawMessage(`null`), Checkout: json.RawMessage(`{}`), ObservedAt: time.Now(), ProjectionFingerprint: string(raw)}, registry.CatalogEvent{DedupeKey: "limited", Type: "session.upserted", EntityID: row.ID, Payload: json.RawMessage(`{}`)}); err != nil {
		t.Fatal(err)
	}
	state, err := d.readSessionView(context.Background(), sessionViewRequest{Scope: "current", Limit: 200, Filters: SessionViewFilters{Attention: true}})
	if err != nil || len(state.Sessions) != 1 || state.Sessions[0].Attention.Kind != "usageLimit" || !state.View.Families[0].Pinned {
		t.Fatalf("state=%+v err=%v", state, err)
	}
}

func TestAStoppedSessionShowsAsStoppedAndNeedsThePerson(t *testing.T) {
	d, store, _, _, _ := daemonFixture(t)
	stop := &surface.TurnStop{TurnID: "u1", At: time.Now().Add(-time.Minute), Reason: "Claude API error: flagged", Refused: true}
	row := dashboardSession{ID: "stopped", Name: "Stopped", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeHost, Status: surface.StatusIdle, TurnStop: stop}
	raw, _ := json.Marshal(row)
	if _, _, err := store.RecordCatalogSession(registry.CatalogSessionState{Session: surface.Session{ID: row.ID, Name: row.Name, Surface: row.Surface, RuntimeKind: row.RuntimeKind, Status: row.Status, TurnStop: stop}, Project: json.RawMessage(`null`), Checkout: json.RawMessage(`{}`), ObservedAt: time.Now(), ProjectionFingerprint: string(raw)}, registry.CatalogEvent{DedupeKey: "stopped", Type: "session.upserted", EntityID: row.ID, Payload: json.RawMessage(`{}`)}); err != nil {
		t.Fatal(err)
	}
	if stored, err := store.Session("stopped"); err != nil || stored.TurnStop == nil || !stored.TurnStop.At.Equal(stop.At) || *stored.TurnStop != (surface.TurnStop{TurnID: stop.TurnID, At: stored.TurnStop.At, Reason: stop.Reason, Refused: true}) {
		t.Fatalf("stored stop = %+v err=%v", stored, err)
	}
	hostID := "h0123456789ab"
	if _, err := store.AddHost(registry.PairedHost{ID: hostID, Name: "peer", Endpoint: "https://peer.example", Address: "100.64.0.2", Token: "synthetic"}); err != nil {
		t.Fatal(err)
	}
	remote := surface.Session{ID: "remote", Name: "remote", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusIdle}
	mirrored, _ := json.Marshal(dashboardSession{ID: "remote", Name: "remote", Surface: remote.Surface, Status: remote.Status, TurnStop: &surface.TurnStop{TurnID: "turn-1", Reason: "Codex error: exceeded retry limit"}, Attention: &daemonapi.SessionAttention{Kind: "stopped", Reason: "Codex error: exceeded retry limit"}})
	if _, _, err := store.ApplyHostCatalogRow(hostID, registry.HostCatalogRow{Session: remote, EntityID: hostID + "::remote", Projection: mirrored, Project: json.RawMessage(`null`), Checkout: json.RawMessage(`{}`), ObservedAt: time.Now()}); err != nil {
		t.Fatal(err)
	}
	state, err := d.readSessionView(context.Background(), sessionViewRequest{Scope: "all", Limit: 200, Filters: SessionViewFilters{Status: "stopped"}})
	if err != nil || len(state.Sessions) != 2 {
		t.Fatalf("state=%+v err=%v", state, err)
	}
	for _, got := range state.Sessions {
		if got.Display.Kind != "stopped" || got.Display.Label != "Stopped" || got.Attention == nil || got.Attention.Kind != "stopped" {
			t.Fatalf("%s: display=%+v attention=%+v", got.ID, got.Display, got.Attention)
		}
	}
	reasons := state.Sessions[0].Display.Detail + "\n" + state.Sessions[1].Display.Detail
	if !strings.Contains(reasons, "start a new one") || !strings.Contains(reasons, "exceeded retry limit") {
		t.Fatalf("details = %q", reasons)
	}
}
