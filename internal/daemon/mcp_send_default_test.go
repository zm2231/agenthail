package daemon

import (
	"slices"
	"strings"
	"testing"

	"github.com/zm2231/agenthail/internal/agentroles"
	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/dashconfig"
	"github.com/zm2231/agenthail/internal/deliverypolicy"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func busyTarget(t *testing.T, r *registry.Registry, fake *daemonSurface, to surface.Session) {
	t.Helper()
	fake.caps = surface.Capabilities{Send: true, Steer: true}
	fake.rejectBusy = true
	to.Status = surface.StatusBusy
	fake.sessions[to.ID] = to
	fake.observations[to.ID] = &surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "turn-1"}
	if err := r.RecordObservedSession(to); err != nil {
		t.Fatal(err)
	}
}

func steeredText(fake *daemonSurface, text string) bool {
	return slices.ContainsFunc(fake.steered, func(m string) bool { return strings.Contains(m, text) })
}

func setBusyDelivery(t *testing.T, mode deliverypolicy.Mode) {
	t.Helper()
	if err := dashconfig.Save(dashconfig.Config{BusyDelivery: mode}); err != nil {
		t.Fatal(err)
	}
}

func TestASendWithNoModeFollowsTheBusyDeliverySettingAndAModeOverridesIt(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	d, r, fake, from, to := daemonFixture(t)
	busyTarget(t, r, fake, to)
	peer := mcpSession(t, mcpServer(t, d), issueMCPToken(t, d, from))
	send := func(message, mode string) {
		t.Helper()
		args := map[string]any{"target": to.ID, "message": message}
		if mode != "" {
			args["mode"] = mode
		}
		if out, refused := callMCP(t, peer, "agenthail_send", args); refused {
			t.Fatalf("%s: %v", message, out)
		}
	}

	setBusyDelivery(t, deliverypolicy.Steer)
	send("steer by default", "")
	send("queue asked for", "queue")
	setBusyDelivery(t, deliverypolicy.Queue)
	send("queue by default", "")
	send("now asked for", "now")

	if !steeredText(fake, "steer by default") || !steeredText(fake, "now asked for") || steeredText(fake, "queue asked for") || steeredText(fake, "queue by default") || r.QueueCount(to.ID) != 2 {
		t.Fatalf("steered=%q queued=%d, want the setting followed unless the send names a mode", fake.steered, r.QueueCount(to.ID))
	}
}

func TestAnIdentitysOwnSendModeWinsOverTheBusyDeliverySettingUntilSetBackToDefault(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	setBusyDelivery(t, deliverypolicy.Steer)
	d, r, fake, _, to := daemonFixture(t)
	busyTarget(t, r, fake, to)
	kat := remoteIdentityClient(t, mcpServer(t, d).URL, bindRemoteIdentity(t, r, "kat"))
	setMode := func(mode string) {
		t.Helper()
		if _, err := d.setIdentitySettings(t.Context(), daemonapi.CLIActor, daemonapi.IdentitySettingsRequest{Identity: "kat", SendMode: mode}); err != nil {
			t.Fatal(err)
		}
	}

	setMode(registry.SendModeQueue)
	if out, refused := callMCP(t, kat, "agenthail_send", map[string]any{"target": to.ID, "message": "kat queues"}); refused {
		t.Fatalf("kat's send: %v", out)
	}
	setMode(registry.SendModeDefault)
	if out, refused := callMCP(t, kat, "agenthail_send", map[string]any{"target": to.ID, "message": "kat follows the setting"}); refused {
		t.Fatalf("kat's send: %v", out)
	}
	if steeredText(fake, "kat queues") || !slices.Contains(fake.steeredAs, "[from @kat] kat follows the setting") || r.QueueCount(to.ID) != 1 {
		t.Fatalf("steered=%q queued=%d", fake.steeredAs, r.QueueCount(to.ID))
	}
	identity, err := r.AgentIdentityNamed("kat")
	if err != nil {
		t.Fatal(err)
	}
	if mode, err := r.IdentitySendMode(identity.SessionID); err != nil || mode != "" {
		t.Fatalf("mode=%q err=%v, want default to clear the identity's own mode", mode, err)
	}
}

func pairedBusyWorker(t *testing.T) (hostTargets, *toldPerson) {
	t.Helper()
	h := newHostTargets(t, true)
	person := &toldPerson{}
	h.local.daemon.notifyDesktop = person.notify
	h.remote.fake.mu.Lock()
	h.remote.fake.rejectBusy = true
	worker := h.remote.fake.sessions["remote-c"]
	worker.Status = surface.StatusBusy
	h.remote.fake.sessions["remote-c"] = worker
	h.remote.fake.mu.Unlock()
	return h, person
}

func TestASendNowToABusySessionOnAPairedHostIsAMessageNotAControl(t *testing.T) {
	h, person := pairedBusyWorker(t)
	setBusyDelivery(t, deliverypolicy.Steer)
	setRoleDecision(t, h.local.reg, agentroles.Lead, "overseen-control", agentroles.Ask)
	setRoleDecision(t, h.local.reg, agentroles.Lead, "remote-project-control", agentroles.Ask)

	if out, refused := h.send(t, "vps::@builder", "the answer is left", nil); refused || !h.reached("steer:") {
		t.Fatalf("a send with no mode to a busy session on the paired host: refused=%v out=%v delivered=%q", refused, out, h.remote.fake.delivered())
	}
	if out, refused := h.send(t, "vps::@builder", "later, please", map[string]any{"mode": "queue"}); refused || h.reached("steer:later") {
		t.Fatalf("a queued send steered: refused=%v out=%v delivered=%q", refused, out, h.remote.fake.delivered())
	}
	if told := person.told(); len(told) != 0 {
		t.Fatalf("a message told the person %q", told)
	}
}
