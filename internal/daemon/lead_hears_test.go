package daemon

import (
	"context"
	"encoding/json"
	"maps"
	"slices"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func TestTheSnapshotMarksTheLeadThatHoldsAProjectsReviews(t *testing.T) {
	f := newCoordinatorFixture(t)
	if lead := f.projectLead(t); !lead.Hears {
		t.Fatalf("this host's only lead hears its project: %+v", lead)
	}
	const peer, conversation = "h0123456789ab", "moving-lead"
	if _, err := f.r.AddHost(registry.PairedHost{ID: peer, Name: "peer", Endpoint: "https://peer.example.ts.net:7412", Address: "100.64.0.2", Token: "ahd_synthetic"}); err != nil {
		t.Fatal(err)
	}
	if err := f.r.PutHostCoordinator(peer, registry.CoordinatorEntry{ProjectID: "project-fixture", ProjectRoot: "/srv/fixture", Name: "peer-lead", Surface: "claude", SessionID: peer + "::other", ChangedAt: time.Now()}); err != nil {
		t.Fatal(err)
	}
	state, err := f.daemon.dashboardState(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	heard := map[string]bool{}
	for _, project := range state.Projects {
		if project.ID == "project-fixture" {
			for _, c := range project.Coordinators {
				heard[c.Name] = c.Hears
			}
		}
	}
	if !heard["fixture-lead"] || heard["peer-lead"] || len(heard) != 2 {
		t.Fatalf("with a lead on each host only this host's own hears: %v", heard)
	}
	reviewed := f.daemon.reviewProjects(nil)
	if !slices.ContainsFunc(slices.Collect(maps.Values(reviewed)), func(p reviewProject) bool { return p.id == "project-fixture" && p.lead != "" }) {
		t.Fatalf("the review queue holds the lead's reviews back even with no session rows: %+v", reviewed)
	}

	peerOnly := registry.CoordinatorSpec{ProjectID: "project-peer-only", HostID: peer, Name: "away-lead"}
	if err := f.r.PutHostCoordinator(peer, registry.CoordinatorEntry{ProjectID: peerOnly.ProjectID, ProjectRoot: "/srv/away", Name: peerOnly.Name, Surface: "claude", SessionID: peer + "::" + conversation, ChangedAt: time.Now()}); err != nil {
		t.Fatal(err)
	}
	if f.daemon.hearingLead(peerOnly) {
		t.Fatal("a peer's lead whose conversation no host is known to run holds nothing, so its reviews go to the person")
	}
	entity := peer + "::" + conversation
	if _, _, err := f.r.ApplyHostCatalogRow(peer, registry.HostCatalogRow{Session: surface.Session{ID: conversation, Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeHost}, EntityID: entity, Projection: json.RawMessage(`{"id":"` + entity + `"}`)}); err != nil {
		t.Fatal(err)
	}
	if !f.daemon.hearingLead(peerOnly) {
		t.Fatal("once its host is known to run the conversation, the lead holds the project's reviews")
	}
}
