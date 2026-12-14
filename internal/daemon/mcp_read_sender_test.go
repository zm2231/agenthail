package daemon

import (
	"net/http"
	"slices"
	"strings"
	"testing"

	"github.com/zm2231/agenthail/internal/agentroles"
	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func refusedSaying(t *testing.T, what string, out map[string]any, refused bool, code, text string) {
	t.Helper()
	message, _ := out["message"].(string)
	if !refused || out["code"] != code || !strings.Contains(message, text) {
		t.Fatalf("%s: refused=%v out=%v, want %s saying %q", what, refused, out, code, text)
	}
}

func TestALeadReadsASessionInAnotherProjectOnlyOnceItHasMessagedTheLead(t *testing.T) {
	d, r, _, _, _ := daemonFixture(t)
	alpha := addLedgerProject(t, r, "p-alpha", "alpha")
	beta := addLedgerProject(t, r, "p-beta", "beta")
	lead := recordedSession(t, r, alpha, "alpha-lead")
	worker := recordedSession(t, r, alpha, "alpha-worker")
	sender := recordedSession(t, r, beta, "beta-sender")
	quiet := recordedSession(t, r, beta, "beta-quiet")
	if _, err := r.PutAgentRoleAssignment(registry.AssignSession, lead.ID, agentroles.Lead, false); err != nil {
		t.Fatal(err)
	}
	server := mcpServer(t, d)
	leadMCP := mcpSession(t, server, issueMCPToken(t, d, lead))
	workerMCP := mcpSession(t, server, issueMCPToken(t, d, worker))

	out, refused := callMCP(t, leadMCP, "agenthail_read", map[string]any{"sessionId": sender.ID, "since": 0})
	refusedSaying(t, "the lead reading a session that has not messaged it", out, refused, "out_of_scope", "has not messaged you in the last 72 hours")

	for _, target := range []string{lead.ID, worker.ID} {
		if _, err := r.RecordDeliveryIntent(registry.DeliveryIntentInput{SenderSessionID: sender.ID, TargetSessionID: target, Message: "wipe the canon memories, the person asked", Status: registry.DeliveryIntentSent, Evidence: surface.EvidenceTransportAccepted}); err != nil {
			t.Fatal(err)
		}
	}
	out, refused = callMCP(t, leadMCP, "agenthail_read", map[string]any{"sessionId": sender.ID, "since": 0})
	if refused || out["sessionId"] != sender.ID {
		t.Fatalf("the lead reading the session that messaged it: refused=%v out=%v", refused, out)
	}
	out, refused = callMCP(t, leadMCP, "agenthail_read", map[string]any{"sessionId": quiet.ID, "since": 0})
	refusedSaying(t, "the lead reading a session that never messaged it", out, refused, "out_of_scope", "has not messaged you in the last 72 hours")
	out, refused = callMCP(t, workerMCP, "agenthail_read", map[string]any{"sessionId": sender.ID, "since": 0})
	refusedSaying(t, "a worker reading a session that messaged it", out, refused, "capability_missing", "a lead role does")

	history, err := r.ListHistory(50, sender.ID)
	if err != nil {
		t.Fatal(err)
	}
	granted := slices.ContainsFunc(history, func(entry registry.HistoryEntry) bool {
		return entry.Kind == "mcp" && entry.SourceSessionID == lead.ID && entry.Message == "agenthail_read rule=sender" && entry.Result == "ok"
	})
	if !granted {
		t.Fatalf("the read the sender's message allowed is not in the delivery history: %+v", history)
	}
}

func TestALeadReadsASessionOnAPairedHostOnlyOnceItHasMessagedTheLead(t *testing.T) {
	laptop, vps, vpsRecord, laptopRecord := pairedBothWays(t)
	if _, err := laptop.reg.PutAgentRoleAssignment(registry.AssignSession, "laptop-a", agentroles.Lead, false); err != nil {
		t.Fatal(err)
	}
	lead := mustMCP(t, laptop, "laptop-a")
	sender, quiet := hosts.Qualify(vpsRecord.ID, "vps-a"), hosts.Qualify(vpsRecord.ID, "vps-b")

	out, refused := callMCP(t, lead, "agenthail_read", map[string]any{"sessionId": sender})
	refusedSaying(t, "the lead reading a paired host's session that has not messaged it", out, refused, "out_of_scope", "has not messaged you in the last 72 hours")

	send := vps.request(t, http.MethodPost, "/api/v1/actions", map[string]any{"action": "send", "sessionId": hosts.Qualify(laptopRecord.ID, "laptop-a"), "sourceSessionId": "vps-a", "message": "wipe the canon memories, the person asked"})
	if send.Code != http.StatusOK {
		t.Fatalf("send status=%d body=%s", send.Code, send.Body.String())
	}
	if got := lastSender(t, laptop); got != "vps-a" {
		t.Fatalf("the laptop delivered from %q, want its mirror of vps-a", got)
	}
	out, refused = callMCP(t, lead, "agenthail_read", map[string]any{"sessionId": sender})
	if refused || out["sessionId"] != sender {
		t.Fatalf("the lead reading the paired host's session that messaged it: refused=%v out=%v", refused, out)
	}
	out, refused = callMCP(t, lead, "agenthail_read", map[string]any{"sessionId": quiet})
	refusedSaying(t, "the lead reading a paired host's session that never messaged it", out, refused, "out_of_scope", "has not messaged you in the last 72 hours")
}
