package daemon

import (
	"fmt"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func shownNeedOf(t *testing.T, node *federationNode, id string) string {
	t.Helper()
	state, err := node.daemon.readSessionView(t.Context(), sessionViewRequest{Scope: "all", Limit: 200, Members: true})
	if err != nil {
		t.Fatal(err)
	}
	for _, row := range state.Sessions {
		if row.ID != id {
			continue
		}
		attention := "none"
		if row.Attention != nil {
			attention = row.Attention.Kind
		}
		return fmt.Sprintf("%s, attention %s, held by %q", row.Display.Label, attention, row.HeldBy)
	}
	return "not listed"
}

func awaitShownNeed(t *testing.T, node *federationNode, id, want string) {
	t.Helper()
	got := ""
	for deadline := time.Now().Add(10 * time.Second); time.Now().Before(deadline); time.Sleep(20 * time.Millisecond) {
		if got = shownNeedOf(t, node, id); got == want {
			return
		}
	}
	t.Fatalf("%s shown as %s, want %s", id, got, want)
}

func (l leadAcrossHosts) leadEndsTurn(t *testing.T, turnID string, end map[string]any) {
	t.Helper()
	lead, err := l.vps.reg.Session("vps-a")
	if err != nil {
		t.Fatal(err)
	}
	client := mcpSession(t, mcpServer(t, l.vps.daemon), issueMCPToken(t, l.vps.daemon, *lead))
	hostTurn(t, l.vps, "vps-a", turnID, "", func() {
		if out, refused := callMCP(t, client, "agenthail_end_turn", end); refused {
			t.Fatalf("end turn refused: %v", out)
		}
	})
	l.vps.daemon.background.wait()
	l.vps.daemon.publishCatalogPresence()
	l.laptop.daemon.discoverCatalog(t.Context())
	l.laptop.daemon.publishCatalogPresence()
}

func (l leadAcrossHosts) workerWaitsOnPrompt(t *testing.T, ref string) {
	t.Helper()
	l.laptop.fake.mu.Lock()
	worker := l.laptop.fake.sessions[l.worker]
	worker.Status = surface.StatusBusy
	worker.WaitingOn = &surface.Waiting{Kind: surface.WaitingApproval, ID: ref, Answerable: true}
	l.laptop.fake.sessions[l.worker] = worker
	l.laptop.fake.mu.Unlock()
	l.laptop.daemon.discoverCatalog(t.Context())
	l.laptop.daemon.publishCatalogPresence()
}

func TestAPairedHostShowsAWorkersPromptAsItsOwnerDoesWhileTheLeadHoldsItAndOncePassedOn(t *testing.T) {
	l := leadOnTheOtherHost(t)
	ask := l.prompt(t, "prompt-1")
	l.workerWaitsOnPrompt(t, "prompt-1")
	vps := mustHostID(t, l.vps)
	if got := shownNeedOf(t, l.laptop, l.worker); got != `Waiting on @widget-lead, attention none, held by "`+hosts.Qualify(vps, "vps-a")+`"` {
		t.Fatalf("the worker's own host shows %s", got)
	}
	awaitShownNeed(t, l.vps, l.workerQ, `Waiting on @widget-lead, attention none, held by "vps-a"`)

	person := principal{ID: localDashboardPrincipal, Kind: principalPerson}
	if reply := l.vps.daemon.doAction(t.Context(), person, dashboardActionRequest{Action: "coordinator-set", SessionID: "vps-a", Name: "skipper", Replace: true}); reply.Status != 200 {
		t.Fatalf("coordinator-set status=%d %s", reply.Status, reply.Body)
	}
	l.vps.daemon.discoverCatalog(t.Context())
	awaitShownNeed(t, l.laptop, l.worker, `Waiting on @skipper, attention none, held by "`+hosts.Qualify(vps, "vps-a")+`"`)
	// Test nodes run no status pass, whose lead check republishes the worker after the mirrored rename.
	l.laptop.daemon.syncLeads()
	awaitShownNeed(t, l.vps, l.workerQ, `Waiting on @skipper, attention none, held by "vps-a"`)

	l.leadEndsTurn(t, "turn-1", map[string]any{"headline": "Ready", "waitingOn": "Pick a layout"})
	if got := shownNeedOf(t, l.laptop, l.worker); got != `Waiting on @skipper, attention none, held by "`+hosts.Qualify(vps, "vps-a")+`"` {
		t.Fatalf("with its lead waiting on the person the worker's own host shows %s", got)
	}

	l.laptop.daemon.escalateAsk(ask, "", registry.AskEscalated)
	l.laptop.daemon.discoverCatalog(t.Context())
	l.laptop.daemon.publishCatalogPresence()
	if got := shownNeedOf(t, l.laptop, l.worker); got != `Waiting on you, attention request, held by ""` {
		t.Fatalf("with its prompt passed on the worker's own host shows %s", got)
	}
	awaitShownNeed(t, l.vps, l.workerQ, `Waiting on you, attention request, held by ""`)

	l.laptop.fake.mu.Lock()
	worker := l.laptop.fake.sessions[l.worker]
	worker.WaitingOn = nil
	l.laptop.fake.sessions[l.worker] = worker
	l.laptop.fake.mu.Unlock()
	l.laptop.daemon.discoverCatalog(t.Context())
	awaitShownNeed(t, l.vps, l.workerQ, `Working, attention none, held by ""`)
}

func TestAPairedHostNamesTheHolderOfAPromptAsItsOwnerDoesWhenItCannotTellTheHoldersRole(t *testing.T) {
	l := leadOnTheOtherHost(t)
	cwd := l.laptop.fake.sessions[l.worker].Cwd
	moveSession(t, l.laptop, "laptop-starter", cwd, time.Now())
	if err := l.laptop.reg.RecordSessionOrigin(registry.OriginOf(l.worker, "laptop-starter")); err != nil {
		t.Fatal(err)
	}
	l.laptop.daemon.discoverCatalog(t.Context())
	if ask := l.prompt(t, "prompt-1"); ask.RoutedTo != "laptop-starter" {
		t.Fatalf("the prompt went to %q, want the session that started the worker", ask.RoutedTo)
	}
	l.workerWaitsOnPrompt(t, "prompt-1")
	starter := hosts.Qualify(mustHostID(t, l.laptop), "laptop-starter")
	if got := shownNeedOf(t, l.laptop, l.worker); got != `Waiting on the session that started it, attention none, held by "laptop-starter"` {
		t.Fatalf("the worker's own host shows %s", got)
	}
	awaitShownNeed(t, l.vps, l.workerQ, `Waiting on the session that started it, attention none, held by "`+starter+`"`)
}

func TestAPairedHostShowsAWaitOnThePersonAndItsSetAsideAsItsOwnerDoes(t *testing.T) {
	l := leadOnTheOtherHost(t)
	leadQ := hosts.Qualify(mustHostID(t, l.vps), "vps-a")
	l.leadEndsTurn(t, "turn-1", map[string]any{"headline": "Ready", "waitingOn": "Pick a layout"})
	if got := shownNeedOf(t, l.vps, "vps-a"); got != `Needs you, attention turn, held by ""` {
		t.Fatalf("the lead's own host shows %s", got)
	}
	awaitShownNeed(t, l.laptop, leadQ, `Needs you, attention turn, held by ""`)

	mustDismiss(t, l.vps.daemon, dashboardActionRequest{SessionID: "vps-a"})
	if got := shownNeedOf(t, l.vps, "vps-a"); got != `Set aside, attention none, held by ""` {
		t.Fatalf("after Not now the lead's own host shows %s", got)
	}
	awaitShownNeed(t, l.laptop, leadQ, `Set aside, attention none, held by ""`)
}
