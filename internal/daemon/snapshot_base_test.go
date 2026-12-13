package daemon

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/apitime"
	"github.com/zm2231/agenthail/internal/dashconfig"
	"github.com/zm2231/agenthail/internal/deliverypolicy"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/testkit"
)

func baseFixture(t *testing.T) (*Daemon, *registry.Registry, *daemonSurface, *dashboardServer, http.Handler, string) {
	t.Helper()
	t.Setenv("HOME", t.TempDir())
	d, reg, fake, _, _ := daemonFixture(t)
	cwd := testkit.GitRepo(t)
	for _, id := range []string{"from", "to"} {
		session := fake.sessions[id]
		session.Cwd = cwd
		session.LastActive = time.Now().Add(-time.Minute)
		fake.sessions[id] = session
		if err := reg.RecordObservedSession(session); err != nil {
			t.Fatal(err)
		}
	}
	d.discoverCatalog(context.Background())
	dashboard := &dashboardServer{token: "secret"}
	return d, reg, fake, dashboard, d.dashboardHandler(dashboard), cwd
}

func TestTheBaseSnapshotCarriesNoSessionStateAndItsTagIgnoresSessionActivity(t *testing.T) {
	d, reg, fake, _, handler, cwd := baseFixture(t)
	first := getSnapshot(t, handler, "/api/v1/snapshot?sessions=none", "")
	tag := first.Header().Get("ETag")
	if first.Code != http.StatusOK || tag == "" {
		t.Fatalf("status=%d etag=%q", first.Code, tag)
	}
	var body map[string]json.RawMessage
	if err := json.Unmarshal(first.Body.Bytes(), &body); err != nil {
		t.Fatal(err)
	}
	for _, absent := range []string{"sessions", "totalSessions", "counts", "history", "nextCursor"} {
		if _, ok := body[absent]; ok {
			t.Fatalf("the base carries %q", absent)
		}
	}
	var projects []map[string]json.RawMessage
	if err := json.Unmarshal(body["projects"], &projects); err != nil || len(projects) == 0 {
		t.Fatalf("projects=%s err=%v", body["projects"], err)
	}
	for _, project := range projects {
		if _, ok := project["lastActive"]; ok {
			t.Fatalf("a base project carries activity: %v", project)
		}
		if _, ok := project["sessionCount"]; ok {
			t.Fatalf("a base project carries a session count: %v", project)
		}
	}

	busy := fake.sessions["from"]
	busy.Status = surface.StatusBusy
	busy.LastActive = time.Now()
	fake.sessions["from"] = busy
	d.discoverCatalog(context.Background())
	d.publishEvent("session.updated", "from", nil)
	d.publishEvent("turn.completed", "from", nil)
	if held := getSnapshot(t, handler, "/api/v1/snapshot?sessions=none", tag); held.Code != http.StatusNotModified {
		t.Fatalf("session activity moved the base tag: status=%d etag=%q want %q", held.Code, held.Header().Get("ETag"), tag)
	}

	if _, err := reg.SetCoordinator(registry.CoordinatorSpec{ProjectID: projectIDFor(t, body), ProjectRoot: cwd, Name: "base-lead", Surface: string(surface.KindCodex), Cwd: cwd}, registry.CoordinatorChange{SessionID: "to"}); err != nil {
		t.Fatal(err)
	}
	d.syncLeads()
	led := getSnapshot(t, handler, "/api/v1/snapshot?sessions=none", tag)
	if led.Code != http.StatusOK || led.Header().Get("ETag") == tag {
		t.Fatalf("a new lead kept the base tag: status=%d", led.Code)
	}
	tag = led.Header().Get("ETag")

	config, err := dashconfig.Load()
	if err != nil {
		t.Fatal(err)
	}
	config.BusyDelivery = deliverypolicy.Steer
	if err := dashconfig.Save(config); err != nil {
		t.Fatal(err)
	}
	d.publishEvent("settings.updated", "", nil)
	if changed := getSnapshot(t, handler, "/api/v1/snapshot?sessions=none", tag); changed.Code != http.StatusOK || changed.Header().Get("ETag") == tag {
		t.Fatalf("a settings change kept the base tag: status=%d", changed.Code)
	}
}

func projectIDFor(t *testing.T, base map[string]json.RawMessage) string {
	t.Helper()
	var projects []struct {
		Checkouts []struct {
			ProjectID string `json:"projectId"`
		} `json:"checkouts"`
	}
	if err := json.Unmarshal(base["projects"], &projects); err != nil || len(projects) == 0 || len(projects[0].Checkouts) == 0 {
		t.Fatalf("no checkout in %s", base["projects"])
	}
	return projects[0].Checkouts[0].ProjectID
}

func TestProjectActivityComesFromTheDaemonWithItsOwnTag(t *testing.T) {
	d, _, fake, _, handler, _ := baseFixture(t)
	first := getSnapshot(t, handler, "/api/v1/projects/activity", "")
	tag := first.Header().Get("ETag")
	var page projectActivityPage
	if err := json.Unmarshal(first.Body.Bytes(), &page); err != nil || first.Code != http.StatusOK || tag == "" {
		t.Fatalf("status=%d etag=%q err=%v", first.Code, tag, err)
	}
	if len(page.Projects) != 1 || page.Projects[0].SessionCount != 2 || len(page.Projects[0].Checkouts) != 1 || page.Projects[0].Checkouts[0].SessionCount != 2 || page.Projects[0].LastActive.IsZero() {
		t.Fatalf("activity=%+v", page.Projects)
	}
	if held := getSnapshot(t, handler, "/api/v1/projects/activity", tag); held.Code != http.StatusNotModified {
		t.Fatalf("unchanged activity status=%d", held.Code)
	}
	later := fake.sessions["from"]
	later.LastActive = time.Now().Add(time.Second)
	fake.sessions["from"] = later
	d.discoverCatalog(context.Background())
	if moved := getSnapshot(t, handler, "/api/v1/projects/activity", tag); moved.Code != http.StatusOK || moved.Header().Get("ETag") == tag {
		t.Fatalf("new activity kept the tag: status=%d", moved.Code)
	}
}

func TestProjectActivityMatchesTheSnapshotsProjectsAfterAnArchive(t *testing.T) {
	d, reg, _, _, handler, _ := baseFixture(t)
	if err := reg.ArchiveSession("from", time.Now()); err != nil {
		t.Fatal(err)
	}
	d.discoverCatalog(context.Background())
	d.dashboard.Load().invalidate()
	response := getSnapshot(t, handler, "/api/v1/projects/activity", "")
	var page projectActivityPage
	if err := json.Unmarshal(response.Body.Bytes(), &page); err != nil {
		t.Fatal(err)
	}
	state, err := d.dashboardState(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	wire, _ := apitime.Marshal(newProjectActivity(state))
	var want projectActivityPage
	if err := json.Unmarshal(wire, &want); err != nil {
		t.Fatal(err)
	}
	got, _ := json.Marshal(page)
	expected, _ := json.Marshal(want)
	if string(got) != string(expected) || len(page.Projects) != 1 || page.Projects[0].SessionCount != 1 {
		t.Fatalf("activity %s, snapshot projects %s", got, expected)
	}
}

func TestAPairedHostMirrorStillGetsTheFullCatalogWhenItAsksForNoSessions(t *testing.T) {
	d, _, _, dashboard, _, _ := baseFixture(t)
	request := httptest.NewRequest(http.MethodGet, "/api/v1/snapshot?sessions=none", nil)
	request = request.WithContext(context.WithValue(request.Context(), apiHostPrincipalContextKey{}, apiHostPrincipal{host: true, hostID: "h1"}))
	response := httptest.NewRecorder()
	d.dashboardStateCached(dashboard, response, request)
	var body map[string]json.RawMessage
	if response.Code != http.StatusOK || json.Unmarshal(response.Body.Bytes(), &body) != nil {
		t.Fatalf("status=%d %s", response.Code, response.Body.String())
	}
	if _, ok := body["sessions"]; !ok {
		t.Fatal("a mirror request was answered with the base")
	}
}

func TestTheBaseSnapshotCarriesEachProjectsToolsSetting(t *testing.T) {
	_, _, _, _, handler, _ := baseFixture(t)
	read := func(tag string) (*httptest.ResponseRecorder, map[string]json.RawMessage, []struct {
		ID  string `json:"id"`
		MCP string `json:"mcp"`
	}) {
		t.Helper()
		response := getSnapshot(t, handler, "/api/v1/snapshot?sessions=none", tag)
		var body map[string]json.RawMessage
		var projects []struct {
			ID  string `json:"id"`
			MCP string `json:"mcp"`
		}
		if response.Code == http.StatusOK {
			if err := json.Unmarshal(response.Body.Bytes(), &body); err != nil {
				t.Fatal(err)
			}
			if err := json.Unmarshal(body["projects"], &projects); err != nil || len(projects) == 0 {
				t.Fatalf("projects=%s err=%v", body["projects"], err)
			}
		}
		return response, body, projects
	}
	first, _, projects := read("")
	if projects[0].MCP != registry.ProjectMCPOn {
		t.Fatalf("a project without a setting reads %q, want on", projects[0].MCP)
	}
	request := httptest.NewRequest(http.MethodPost, "/api/v1/actions", strings.NewReader(`{"action":"project-setting","projectId":"`+projects[0].ID+`","setting":"mcp","value":"off"}`))
	request.Header.Set("Authorization", "Bearer secret")
	set := httptest.NewRecorder()
	handler.ServeHTTP(set, request)
	if set.Code != http.StatusOK {
		t.Fatalf("project-setting status=%d body=%s", set.Code, set.Body.String())
	}
	changed, _, projects := read(first.Header().Get("ETag"))
	if changed.Code != http.StatusOK || projects[0].MCP != registry.ProjectMCPOff {
		t.Fatalf("after turning the tools off the base reads status=%d projects=%+v", changed.Code, projects)
	}
}

func TestANeverAddedProjectWhoseSessionsAreAllRetiredIsListedWhileItHoldsSomethingToActOn(t *testing.T) {
	d, reg, fake, _, handler, cwd := baseFixture(t)
	root, err := filepath.EvalSymlinks(cwd)
	if err != nil {
		t.Fatal(err)
	}
	for _, id := range []string{"from", "to"} {
		ended := fake.sessions[id]
		ended.Ended, ended.Status, ended.LastActive = true, surface.StatusOffline, time.Now().Add(-48*time.Hour)
		fake.sessions[id] = ended
		if err := reg.ArchiveSession(id, time.Now()); err != nil {
			t.Fatal(err)
		}
	}
	d.discoverCatalog(context.Background())
	if current, err := reg.CatalogSnapshot(); err != nil || len(current.Sessions) != 0 {
		t.Fatalf("the current catalog still has %d sessions, err=%v", len(current.Sessions), err)
	}
	listed := func(step string, want bool) {
		t.Helper()
		d.dashboard.Load().invalidate()
		for _, path := range []string{"/api/v1/snapshot?sessions=none", "/api/v1/snapshot"} {
			response := getSnapshot(t, handler, path, "")
			var body struct {
				Projects []baseProject `json:"projects"`
			}
			if err := json.Unmarshal(response.Body.Bytes(), &body); err != nil || response.Code != http.StatusOK {
				t.Fatalf("%s %s: status=%d err=%v", step, path, response.Code, err)
			}
			got := len(body.Projects) == 1 && !body.Projects[0].Archived && len(body.Projects[0].Checkouts) == 1 && body.Projects[0].Checkouts[0].RootPath == root
			if got != want || !want && len(body.Projects) != 0 {
				t.Fatalf("%s %s: want listed=%t, projects=%+v", step, path, want, body.Projects)
			}
		}
		var page projectActivityPage
		if err := json.Unmarshal(getSnapshot(t, handler, "/api/v1/projects/activity", "").Body.Bytes(), &page); err != nil {
			t.Fatal(err)
		}
		if want && (len(page.Projects) != 1 || page.Projects[0].SessionCount != 0) || !want && len(page.Projects) != 0 {
			t.Fatalf("%s: want listed=%t, activity=%+v", step, want, page.Projects)
		}
	}
	listed("holding nothing", false)

	path := filepath.Join(cwd, ".worktrees", "from")
	if err := reg.BeginWork(registry.WorkRecord{WorktreePath: path, RepoRoot: cwd, Branch: "task/from", BaseRef: "main", BaseCommit: "base"}, time.Now()); err != nil {
		t.Fatal(err)
	}
	if _, err := reg.ActivateWork(path, "from"); err != nil {
		t.Fatal(err)
	}
	if _, err := reg.SettleWork("from", registry.WorkSettledArchived, time.Now()); err != nil {
		t.Fatal(err)
	}
	if err := reg.SetWorkCleanup(path, registry.WorkCleanupKept, "ignored", []string{".env"}); err != nil {
		t.Fatal(err)
	}
	listed("a kept worktree", true)
	project := projectIDOfRetired(t, reg)
	settledRows := func(filter string) string {
		t.Helper()
		query := url.Values{"scope": {"archived"}, "members": {"1"}, "projectId": {project}, "worktree": {filter}}
		var view SessionViewSnapshot
		if response := getSnapshot(t, handler, "/api/v1/snapshot?"+query.Encode(), ""); response.Code != http.StatusOK || json.Unmarshal(response.Body.Bytes(), &view) != nil {
			t.Fatalf("worktree=%s: status=%d body=%s", filter, response.Code, response.Body.String())
		}
		if len(view.Sessions) != 1 || view.Sessions[0].ID != "from" || view.Sessions[0].Worktree == nil || view.Sessions[0].Worktree.SettledReason != registry.WorkSettledArchived || view.Sessions[0].Worktree.CleanupReason != "ignored" {
			t.Fatalf("worktree=%s: the archived session's kept worktree is not listed to remove: %+v", filter, view.Sessions)
		}
		if view.View == nil || view.View.Filters.Worktree != worktreeFilterSettled {
			t.Fatalf("worktree=%s: filters=%+v, want worktree=settled", filter, view.View)
		}
		rows, _ := json.Marshal(view.Sessions)
		return string(rows) + " revision=" + view.View.Revision
	}
	if settled, merged := settledRows("settled"), settledRows("merged"); settled != merged {
		t.Fatalf("worktree=merged lists %s, worktree=settled lists %s", merged, settled)
	}

	if err := reg.DropWork(path); err != nil {
		t.Fatal(err)
	}
	listed("its worktree gone", false)

	if _, err := reg.SetProjectSetting(project, registry.ProjectSettingMCP, registry.ProjectMCPOff, ""); err != nil {
		t.Fatal(err)
	}
	listed("a setting of its own", true)

	if err := os.RemoveAll(cwd); err != nil {
		t.Fatal(err)
	}
	listed("its folder gone", false)
}

func projectIDOfRetired(t *testing.T, reg *registry.Registry) string {
	t.Helper()
	snapshot, err := reg.CatalogSnapshot()
	if err != nil || len(snapshot.RetiredProjects) != 1 {
		t.Fatalf("retired projects=%v err=%v", snapshot.RetiredProjects, err)
	}
	var found struct {
		ID string `json:"id"`
	}
	if err := json.Unmarshal(snapshot.RetiredProjects[0].Project, &found); err != nil || found.ID == "" {
		t.Fatalf("project %s err=%v", snapshot.RetiredProjects[0].Project, err)
	}
	return found.ID
}

func TestTheOverviewAnswersFromItsLastStateWhileItsRebuildIsHeld(t *testing.T) {
	d, _, _, dashboard, handler, _ := baseFixture(t)
	if first := getSnapshot(t, handler, "/api/v1/snapshot?sessions=none", ""); first.Code != http.StatusOK {
		t.Fatalf("first overview status=%d", first.Code)
	}
	stale := func(response *httptest.ResponseRecorder) bool {
		var base struct {
			Daemon struct {
				Stale bool `json:"stale"`
			} `json:"daemon"`
		}
		if err := json.Unmarshal(response.Body.Bytes(), &base); err != nil {
			t.Fatalf("overview body %s: %v", response.Body, err)
		}
		return base.Daemon.Stale
	}
	dashboard.invalidate()
	d.catalogView.mu.Lock()
	answered := make(chan *httptest.ResponseRecorder, 1)
	go func() { answered <- getSnapshot(t, handler, "/api/v1/snapshot?sessions=none", "") }()
	select {
	case response := <-answered:
		d.catalogView.mu.Unlock()
		if response.Code != http.StatusOK || !stale(response) {
			t.Fatalf("overview while its rebuild is held: status=%d stale=%v; want the last state marked stale", response.Code, stale(response))
		}
	case <-time.After(10 * time.Second):
		d.catalogView.mu.Unlock()
		<-answered
		t.Fatal("the overview waited for its held rebuild instead of answering from its last state")
	}
	testkit.Eventually(t, "the overview current again after its rebuild", 10*time.Second, func() bool {
		response := getSnapshot(t, handler, "/api/v1/snapshot?sessions=none", "")
		return response.Code == http.StatusOK && !stale(response)
	})
}
