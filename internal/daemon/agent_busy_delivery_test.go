package daemon

import (
	"context"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/broadcast"
	"github.com/zm2231/agenthail/internal/dashconfig"
	"github.com/zm2231/agenthail/internal/deliverypolicy"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func TestAnAgentsSendToABusySessionFollowsTheBusyDeliverySettingExceptToItsLead(t *testing.T) {
	pairs := []struct{ name, from, to string }{
		{"worker to lead", "worker", "boss"},
		{"peer to peer", "worker", "peer"},
		{"lead to worker", "boss", "worker"},
	}
	addressOf := map[string]string{"boss": "widget-lead", "worker": "worker", "peer": "peer"}
	for _, policy := range []deliverypolicy.Mode{deliverypolicy.Steer, deliverypolicy.Queue} {
		for _, pair := range pairs {
			t.Run(string(policy)+"/"+pair.name, func(t *testing.T) {
				t.Setenv("HOME", t.TempDir())
				if err := dashconfig.Save(dashconfig.Config{BusyDelivery: policy}); err != nil {
					t.Fatal(err)
				}
				d, r, fake, sessions := busyProjectFixture(t)
				client := mcpSession(t, mcpServer(t, d), issueMCPToken(t, d, sessions[pair.from]))
				message := pair.from + " writes mid-turn"

				reply, refused := callMCP(t, client, "agenthail_send", map[string]any{"target": pair.to, "message": message})
				out, _ := reply["result"].(map[string]any)
				if refused || out == nil {
					t.Fatalf("send refused: %v", reply)
				}
				labelled := "[from @" + addressOf[pair.from] + "] " + message
				switch {
				case policy == deliverypolicy.Steer || pair.to == "boss":
					if !slices.Contains(fake.steeredAs, labelled) || !strings.HasPrefix(out["detail"].(string), "Steered into ") || r.QueueCount(pair.to) != 0 {
						t.Fatalf("receipt=%v steered=%q queued=%d, want it steered into the running turn under the sender's name", out, fake.steeredAs, r.QueueCount(pair.to))
					}
				default:
					if len(fake.steered) != 0 || out["evidence"] != string(surface.EvidenceQueued) || r.QueueCount(pair.to) != 1 {
						t.Fatalf("receipt=%v steered=%q queued=%d, want it queued for the turn's end", out, fake.steered, r.QueueCount(pair.to))
					}
				}
			})
		}
	}
}

func TestAnAgentsQueuedSendKeepsTheSettingItWasSentUnder(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	if err := dashconfig.Save(dashconfig.Config{BusyDelivery: deliverypolicy.Steer}); err != nil {
		t.Fatal(err)
	}
	d, r, fake, sessions := busyProjectFixture(t)
	lead := sessions["boss"]
	lead.WaitingOn = &surface.Waiting{Kind: surface.WaitingQuestion}
	fake.observations[lead.ID] = &surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "turn-1", WaitingOn: lead.WaitingOn}
	client := mcpSession(t, mcpServer(t, d), issueMCPToken(t, d, sessions["worker"]))
	if reply, refused := callMCP(t, client, "agenthail_send", map[string]any{"target": "boss", "message": "after your question"}); refused || reply["result"].(map[string]any)["evidence"] != string(surface.EvidenceQueued) {
		t.Fatalf("a send to a lead waiting on a question: %v", reply)
	}
	rows, err := r.ListQueue(false, d.adapters())
	if err != nil || len(rows) != 1 || rows[0].BusyDelivery != string(deliverypolicy.Steer) {
		t.Fatalf("rows=%+v err=%v, want the queued row to keep the steer it was sent under", rows, err)
	}
}

func busyProjectFixture(t *testing.T) (*Daemon, *registry.Registry, *daemonSurface, map[string]surface.Session) {
	t.Helper()
	d, r, fake, _, _ := daemonFixture(t)
	fake.caps = surface.Capabilities{Send: true, Steer: true}
	fake.rejectBusy = true
	widget := widgetRepo(t, "https://github.com/example/widget.git")
	sessions := map[string]surface.Session{}
	for _, id := range []string{"boss", "worker", "peer"} {
		session := surface.Session{ID: id, Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusBusy, Source: "vscode", Transport: "desktop", Cwd: widget, LastActive: time.Now()}
		sessions[id] = session
		fake.sessions[id] = session
		fake.observations[id] = &surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "turn-" + id}
		if err := r.RecordObservedSession(session); err != nil {
			t.Fatal(err)
		}
		if err := r.SetAlias(id, id); err != nil {
			t.Fatal(err)
		}
	}
	d.discoverCatalog(context.Background())
	project, err := broadcast.FindProject(r, "widget")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := r.SetCoordinator(registry.CoordinatorSpec{ProjectID: project.ID, ProjectRoot: widget, Name: "widget-lead", Surface: string(surface.KindCodex), Cwd: widget}, registry.CoordinatorChange{SessionID: "boss", ChangedBy: "fixture"}); err != nil {
		t.Fatal(err)
	}
	if err := r.RecordSessionOrigin(registry.OriginOf("worker", "boss")); err != nil {
		t.Fatal(err)
	}
	return d, r, fake, sessions
}
