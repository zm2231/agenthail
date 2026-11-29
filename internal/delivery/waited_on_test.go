package delivery

import (
	"context"
	"encoding/json"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/registry/registrytest"
	"github.com/zm2231/agenthail/internal/surface"
)

func TestAMessageHeldForAWaitNamesWhoAnswersIt(t *testing.T) {
	waiting := &surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "turn", WaitingOn: &surface.Waiting{Kind: surface.WaitingApproval, ID: "approval"}}
	cases := []struct {
		name, row, source, detail string
	}{
		{"the person's wait, sent by the person", `{"id":"worker"}`, surface.PersonSessionID, "Queued for worker, which is waiting on you; sends after you answer."},
		{"the person's wait, sent by an agent", `{"id":"worker"}`, "peer", "Queued for worker, which is waiting on the person; sends after the person answers."},
		{"a wait its lead holds, sent by the person", `{"id":"worker","heldBy":"lead","heldByName":"@lead"}`, surface.PersonSessionID, "Queued for worker, which is waiting on @lead; sends after @lead answers."},
		{"a wait its lead holds, sent by the lead", `{"id":"worker","heldBy":"lead","heldByName":"@lead"}`, "lead", "Queued for worker, which is waiting on you; sends after you answer."},
		{"a wait a lead on another host holds, sent by that lead", `{"id":"worker","heldBy":"h0123456789ab::remote-lead","heldByName":"vps::@lead"}`, "remote-lead", "Queued for worker, which is waiting on you; sends after you answer."},
		{"a wait a lead on another host holds, sent by an agent here", `{"id":"worker","heldBy":"h0123456789ab::remote-lead","heldByName":"vps::@lead"}`, "peer", "Queued for worker, which is waiting on vps::@lead; sends after vps::@lead answers."},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			r, err := registry.Open(registrytest.Path(t))
			if err != nil {
				t.Fatal(err)
			}
			defer r.Close()
			session := &surface.Session{ID: "worker", Name: "worker", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusBusy}
			if _, _, err := r.RecordCatalogSession(registry.CatalogSessionState{Session: *session, Project: []byte(`{}`), Checkout: []byte(`{}`), ObservedAt: time.Now().UTC(), ProjectionFingerprint: tc.row}, registry.CatalogEvent{DedupeKey: "session.upserted:worker", Type: "session.upserted", EntityID: "worker", Payload: []byte(`{"session":` + tc.row + `}`)}); err != nil {
				t.Fatal(err)
			}
			for _, id := range []string{"peer", "lead"} {
				if err := r.RecordObservedSession(surface.Session{ID: id, Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop}); err != nil {
					t.Fatal(err)
				}
			}
			if _, err := r.AddHost(registry.PairedHost{ID: "h0123456789ab", Name: "vps", Endpoint: "https://vps.example.ts.net:7412", Address: "100.64.0.2", Token: "ahd_secret"}); err != nil {
				t.Fatal(err)
			}
			remoteLead := surface.Session{ID: "remote-lead", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop}
			if _, _, err := r.ApplyHostCatalogRow("h0123456789ab", registry.HostCatalogRow{Session: remoteLead, EntityID: "h0123456789ab::remote-lead", Projection: json.RawMessage(`{"id":"h0123456789ab::remote-lead","surface":"codex"}`)}); err != nil {
				t.Fatal(err)
			}
			dispatcher := Dispatcher{Registry: r, Oversees: func(string, surface.Session) bool { return true }}
			ctx := surface.WithSourceSessionID(context.Background(), tc.source)
			receipt, err := dispatcher.Steer(ctx, &fakeSurface{observe: waiting, capabilities: surface.Capabilities{Steer: true}}, session, "after the answer", "")
			if err != nil || receipt == nil || receipt.WaitingOn == nil || receipt.Detail != tc.detail {
				t.Fatalf("receipt=%+v err=%v, want detail %q", receipt, err, tc.detail)
			}
		})
	}
}
