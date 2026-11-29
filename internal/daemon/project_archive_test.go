package daemon

import (
	"context"
	"encoding/json"
	"net/http"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/testkit"
)

func archiveProject(t *testing.T, d *Daemon, projectID string) (int, string) {
	t.Helper()
	response := runDashboardAction(t, d, `{"action":"project-archive","projectId":"`+projectID+`"}`)
	return response.Code, response.Body.String()
}

func TestArchivingAProjectArchivesItsSessionsCancelsTheirQueuesAndStaysArchived(t *testing.T) {
	d, r, _, _ := projectsFixture(t)
	projectID := storedProjection(t, r, "from").Project.ID
	if _, err := r.QueueMessageWithOptions("from", "[intent ledger] W48 is in review without a brief", "review-brief:W48", surface.SendOptions{SourceSessionID: surface.SystemSessionID}); err != nil {
		t.Fatal(err)
	}
	_, intentID, err := r.QueueDeliveryWithIntent("to", "please rebase", "", surface.SendOptions{SourceSessionID: "from"})
	if err != nil {
		t.Fatal(err)
	}
	settleCatalog(d)

	if code, body := archiveProject(t, d, projectID); code != http.StatusOK {
		t.Fatalf("project archive: %d %s", code, body)
	}
	settleCatalog(d)
	for _, id := range []string{"from", "to"} {
		if row := storedProjection(t, r, id); !row.Archived || !row.Project.Archived || row.QueueCount != 0 {
			t.Fatalf("%s after the project archive: archived=%t project=%t queued=%d", id, row.Archived, row.Project.Archived, row.QueueCount)
		}
		if got := unarchiveHistory(t, r, id); len(got) != 0 {
			t.Fatalf("%s unarchived: %v", id, got)
		}
	}
	intent, err := r.DeliveryIntent(intentID)
	if err != nil {
		t.Fatal(err)
	}
	if intent.Status != registry.DeliveryIntentFailed || intent.Failure != registry.ArchivedUndelivered {
		t.Fatalf("the sender reads its message as %s %q", intent.Status, intent.Failure)
	}

	if response := runDashboardAction(t, d, `{"action":"project-unarchive","projectId":"`+projectID+`"}`); response.Code != http.StatusOK {
		t.Fatalf("project unarchive: %d %s", response.Code, response.Body)
	}
	settleCatalog(d)
	for _, id := range []string{"from", "to"} {
		if row := storedProjection(t, r, id); row.Archived || row.Project.Archived {
			t.Fatalf("%s stayed archived after the project was unarchived", id)
		}
	}
}

func TestUnarchivingAProjectLeavesASessionArchivedOnItsOwn(t *testing.T) {
	d, r, _, _ := projectsFixture(t)
	projectID := storedProjection(t, r, "from").Project.ID
	archiveFrom(t, d)
	if code, body := archiveProject(t, d, projectID); code != http.StatusOK {
		t.Fatalf("project archive: %d %s", code, body)
	}
	if response := runDashboardAction(t, d, `{"action":"project-unarchive","projectId":"`+projectID+`"}`); response.Code != http.StatusOK {
		t.Fatalf("project unarchive: %d %s", response.Code, response.Body)
	}
	settleCatalog(d)
	if from, to := storedProjection(t, r, "from"), storedProjection(t, r, "to"); !from.Archived || to.Archived {
		t.Fatalf("from archived=%t (archived on its own), to archived=%t (by the project)", from.Archived, to.Archived)
	}
}

var projectHolds = map[string]func(t *testing.T, r *registry.Registry, fake *daemonSurface){
	"is mid-turn": func(t *testing.T, r *registry.Registry, fake *daemonSurface) {
		to := fake.sessions["to"]
		to.Status = surface.StatusBusy
		fake.sessions["to"] = to
		if err := r.RecordObservedSession(to); err != nil {
			t.Fatal(err)
		}
	},
	"is waiting on the person": func(t *testing.T, r *registry.Registry, fake *daemonSurface) {
		if _, err := r.RaiseAsk(registry.Ask{SessionID: "to", Origin: registry.AskOriginAgent, Title: "Ship it?", RoutedTo: registry.AskToPerson}, time.Now()); err != nil {
			t.Fatal(err)
		}
	},
}

func refusedUnchanged(t *testing.T, r *registry.Registry, code int, body, reason string) {
	t.Helper()
	if code != http.StatusConflict || !strings.Contains(body, `"project_busy"`) || !strings.Contains(body, reason) || !strings.Contains(body, `"sessionId":"to"`) {
		t.Fatalf("project archive: %d %s", code, body)
	}
	archive, err := r.ArchiveState()
	if err != nil {
		t.Fatal(err)
	}
	if len(archive.Sessions) != 0 || len(archive.Projects) != 0 {
		t.Fatalf("a refused archive changed something: %+v", archive)
	}
}

func TestAProjectWithASessionMidTurnOrWaitingOnThePersonIsNotArchived(t *testing.T) {
	for reason, hold := range projectHolds {
		t.Run(reason, func(t *testing.T) {
			d, r, fake, _ := projectsFixture(t)
			projectID := storedProjection(t, r, "to").Project.ID
			hold(t, r, fake)
			settleCatalog(d)
			code, body := archiveProject(t, d, projectID)
			refusedUnchanged(t, r, code, body, reason)
		})
	}
}

func gateWaiters(d *Daemon, sessionID string) int {
	d.sendGates.mu.Lock()
	defer d.sendGates.mu.Unlock()
	if lock := d.sendGates.held[sessionID]; lock != nil {
		return lock.refs
	}
	return 0
}

func TestASessionThatStartsWorkWhileTheProjectArchiveWaitsForItRefusesTheArchive(t *testing.T) {
	for reason, hold := range projectHolds {
		t.Run(reason, func(t *testing.T) {
			d, r, fake, _ := projectsFixture(t)
			projectID := storedProjection(t, r, "to").Project.ID
			settleCatalog(d)
			release, _ := d.sendGates.acquire("to", true)
			type answer struct {
				code int
				body string
			}
			done := make(chan answer, 1)
			go func() {
				code, body := archiveProject(t, d, projectID)
				done <- answer{code, body}
			}()
			testkit.Eventually(t, "the archive waits for the session's send gate", 5*time.Second, func() bool { return gateWaiters(d, "to") == 2 })
			hold(t, r, fake)
			release()
			got := <-done
			refusedUnchanged(t, r, got.code, got.body, reason)
		})
	}
}

func TestABusyRowWithNothingRunningDoesNotHoldItsProject(t *testing.T) {
	d, r, fake, _ := projectsFixture(t)
	projectID := storedProjection(t, r, "to").Project.ID
	d.Surfaces = []surface.Surface{closedSurface{fake}}
	projectHolds["is mid-turn"](t, r, fake)
	settleCatalog(d)
	if code, body := archiveProject(t, d, projectID); code != http.StatusOK {
		t.Fatalf("project archive with a busy row its host closed: %d %s", code, body)
	}
}

func TestAProjectArchiveChecksEveryHostBeforeAnyHostArchives(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	upstream := testkit.GitRepo(t)
	remote := newFederationNode(t, "remote-a", "remote-b")
	moveSessions(t, remote, filepath.Join(cloneAt(t, upstream, filepath.Join(t.TempDir(), "vps-gadget")), "src"))
	remote.serve(t, nil)
	local := newFederationNode(t, "local-a")
	moveSessions(t, local, filepath.Join(cloneAt(t, upstream, filepath.Join(t.TempDir(), "laptop-gadget")), "src"))
	local.start(t, testRoots(remote.server))
	local.pair(t, remote, "vps")
	for _, node := range []*federationNode{local, remote} {
		if response := node.request(t, http.MethodPost, "/api/v1/actions", map[string]string{"action": "project-add", "path": node.fake.sessions[map[*federationNode]string{local: "local-a", remote: "remote-a"}[node]].Cwd}); response.Code != http.StatusOK {
			t.Fatalf("add: %d %s", response.Code, response.Body)
		}
		node.daemon.discoverCatalog(context.Background())
	}
	projectID := storedProjection(t, local.reg, "local-a").Project.ID
	testkit.Eventually(t, "the local host lists the project on the vps", 10*time.Second, func() bool {
		hosts, err := local.reg.CatalogProjectHosts(projectID)
		return err == nil && len(hosts) == 1
	})
	archived := func(node *federationNode) registry.ArchiveState {
		state, err := node.reg.ArchiveState()
		if err != nil {
			t.Fatal(err)
		}
		return state
	}

	busy := remote.fake.sessions["remote-a"]
	busy.Status = surface.StatusBusy
	remote.fake.sessions["remote-a"] = busy
	if err := remote.reg.RecordObservedSession(busy); err != nil {
		t.Fatal(err)
	}
	settleCatalog(remote.daemon)
	refused := local.request(t, http.MethodPost, "/api/v1/actions", map[string]string{"action": "project-archive", "projectId": projectID})
	if refused.Code != http.StatusConflict || !strings.Contains(refused.Body.String(), "remote-a") || !strings.Contains(refused.Body.String(), "is mid-turn") {
		t.Fatalf("archive with a session mid-turn on the vps: %d %s", refused.Code, refused.Body)
	}
	if local, remote := archived(local), archived(remote); len(local.Sessions)+len(local.Projects)+len(remote.Sessions)+len(remote.Projects) != 0 {
		t.Fatalf("a refusal on one host left the project half archived: local=%+v vps=%+v", local, remote)
	}

	busy.Status = surface.StatusIdle
	remote.fake.sessions["remote-a"] = busy
	if err := remote.reg.RecordObservedSession(busy); err != nil {
		t.Fatal(err)
	}
	settleCatalog(remote.daemon)
	if response := local.request(t, http.MethodPost, "/api/v1/actions", map[string]string{"action": "project-archive", "projectId": projectID}); response.Code != http.StatusOK {
		t.Fatalf("archive everywhere: %d %s", response.Code, response.Body)
	}
	if local, remote := archived(local), archived(remote); local.ByProject["local-a"] == "" || remote.ByProject["remote-a"] == "" || remote.ByProject["remote-b"] == "" || len(local.Projects) != 1 || len(remote.Projects) != 1 {
		t.Fatalf("archive everywhere: local=%+v vps=%+v", local, remote)
	}
	if response := local.request(t, http.MethodPost, "/api/v1/actions", map[string]string{"action": "project-unarchive", "projectId": projectID}); response.Code != http.StatusOK {
		t.Fatalf("unarchive everywhere: %d %s", response.Code, response.Body)
	}

	remote.stop()
	unchecked := local.request(t, http.MethodPost, "/api/v1/actions", map[string]string{"action": "project-archive", "projectId": projectID})
	var answer struct {
		Checkouts []map[string]any `json:"checkouts"`
	}
	if err := json.Unmarshal(unchecked.Body.Bytes(), &answer); err != nil {
		t.Fatalf("archive with the vps down: %d %s", unchecked.Code, unchecked.Body)
	}
	listed := false
	for _, checkout := range answer.Checkouts {
		listed = listed || checkout["host"] == "vps" && checkout["ok"] == false && strings.Contains(checkout["error"].(string), "could not be checked")
	}
	if unchecked.Code != http.StatusBadGateway || !listed {
		t.Fatalf("archive with the vps down: %d %s", unchecked.Code, unchecked.Body)
	}
	if local, remote := archived(local), archived(remote); local.ByProject["local-a"] == "" || len(local.Projects) != 1 || len(remote.Sessions)+len(remote.Projects) != 0 {
		t.Fatalf("archive with the vps down: local=%+v vps=%+v", local, remote)
	}
}

func TestAnOpenRequestOnAnUnavailableRowHoldsItsProject(t *testing.T) {
	d, r, _, _ := projectsFixture(t)
	settleCatalog(d)
	prior, _, err := r.CatalogProjectionFingerprint("to")
	if err != nil {
		t.Fatal(err)
	}
	row := storedProjection(t, r, "to")
	row.Status = surface.StatusUnknown
	row.WaitingOn = &surface.Waiting{Kind: surface.WaitingInput, ID: "form-1", Since: time.Now(), Open: []string{"form-1"}}
	next, err := json.Marshal(row)
	if err != nil {
		t.Fatal(err)
	}
	if err := d.catalog.updateProjection("to", prior, string(next)); err != nil {
		t.Fatal(err)
	}
	code, body := archiveProject(t, d, row.Project.ID)
	refusedUnchanged(t, r, code, body, "is waiting on the person")
}
