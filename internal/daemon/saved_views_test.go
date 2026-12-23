package daemon

import (
	"bufio"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"reflect"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/buildinfo"
	"github.com/zm2231/agenthail/internal/httpdrain"
	"github.com/zm2231/agenthail/internal/testkit"
)

type savedViewsRead struct {
	Stale  bool `json:"stale"`
	Daemon struct {
		Stale bool `json:"stale"`
		PID   int  `json:"pid"`
	} `json:"daemon"`
	Projects []json.RawMessage `json:"projects"`
	Sessions []json.RawMessage `json:"sessions"`
}

func (r savedViewsRead) stale() bool { return r.Stale || r.Daemon.Stale }

func readSavedViews(t *testing.T, response *httptest.ResponseRecorder) savedViewsRead {
	t.Helper()
	var read savedViewsRead
	if response.Code != http.StatusOK || json.Unmarshal(response.Body.Bytes(), &read) != nil {
		t.Fatalf("status=%d body=%s", response.Code, response.Body)
	}
	return read
}

// The apps' first reads after they connect: the overview, fresh; the full
// snapshot; and the first page of current sessions.
var firstReads = map[string]string{
	"overview":         "/api/v1/snapshot?sessions=none&fresh=1",
	"full snapshot":    "/api/v1/snapshot",
	"current sessions": "/api/v1/snapshot?scope=current&members=1&limit=200",
}

// restart drops what the daemon built in memory, as a new process starts
// with nothing, and reads the views saved when it stopped.
func restart(d *Daemon) *dashboardServer {
	d.presentation.Lock()
	d.presentation.views, d.presentation.epoch = nil, ""
	d.presentation.Unlock()
	d.savedPages.Lock()
	d.savedPages.served, d.savedPages.restored, d.savedPages.warming = nil, nil, nil
	d.savedPages.Unlock()
	after := &dashboardServer{token: "secret"}
	d.restoreViews(after)
	return after
}

func firstReadsBeforeAnyBuild(t *testing.T, d *Daemon, handler http.Handler) map[string]*httptest.ResponseRecorder {
	t.Helper()
	d.catalogView.mu.Lock()
	d.presentation.Lock()
	answered := make(chan map[string]*httptest.ResponseRecorder, 1)
	go func() {
		responses := map[string]*httptest.ResponseRecorder{}
		for name, path := range firstReads {
			responses[name] = getSnapshot(t, handler, path, "")
		}
		answered <- responses
	}()
	release := func() {
		d.presentation.Unlock()
		d.catalogView.mu.Unlock()
	}
	select {
	case responses := <-answered:
		release()
		return responses
	case <-time.After(15 * time.Second):
		release()
		<-answered
		t.Fatal("the first reads after the restart waited for their builds instead of answering from the saved views")
		return nil
	}
}

func TestAfterARestartTheAppsFirstReadsAnswerFromTheSavedViewsBeforeAnyBuild(t *testing.T) {
	d, _, _, before, handler, _ := baseFixture(t)
	built := map[string]savedViewsRead{}
	for name, path := range firstReads {
		built[name] = readSavedViews(t, getSnapshot(t, handler, path, ""))
	}
	d.saveViews(before)
	if info, err := os.Stat(savedViewsPath()); err != nil || info.Mode().Perm() != 0o600 {
		t.Fatalf("saved views: %v, %v; want a file only its user reads", info, err)
	}

	restarted := d.dashboardHandler(restart(d))
	if _, err := os.Stat(savedViewsPath()); !errors.Is(err, fs.ErrNotExist) {
		t.Fatalf("saved views after the start read them: %v; want the file gone, so a run that stops without saving leaves none", err)
	}
	for name, response := range firstReadsBeforeAnyBuild(t, d, restarted) {
		saved := readSavedViews(t, response)
		if !saved.stale() || len(saved.Projects) != len(built[name].Projects) || len(saved.Sessions) != len(built[name].Sessions) || len(saved.Projects)+len(saved.Sessions) == 0 {
			t.Fatalf("%s after the restart: stale=%v projects=%d sessions=%d; want the saved %d projects and %d sessions marked stale", name, saved.stale(), len(saved.Projects), len(saved.Sessions), len(built[name].Projects), len(built[name].Sessions))
		}
		if name != "current sessions" && saved.Daemon.PID != os.Getpid() {
			t.Fatalf("%s after the restart names pid %d; want this daemon's", name, saved.Daemon.PID)
		}
	}
	for name, path := range firstReads {
		testkit.Eventually(t, name+" current once its build lands", 15*time.Second, func() bool {
			return !readSavedViews(t, getSnapshot(t, restarted, path, "")).stale()
		})
	}
}

func restartWithSavedOverview(t *testing.T, builtAgo time.Duration) (*Daemon, *dashboardServer, http.Handler, *eventFollower) {
	t.Helper()
	d, _, _, before, handler, _ := baseFixture(t)
	d.publishEvent("settings.updated", "", nil)
	getSnapshot(t, handler, "/api/v1/snapshot", "")
	before.stateMu.Lock()
	before.state.UpdatedAt = time.Now().Add(-builtAgo).UTC()
	before.stateMu.Unlock()
	d.saveViews(before)
	dashboard := restart(d)
	d.events = newEventHub(d.Registry)
	_, events, _ := d.events.subscribe(0)
	t.Cleanup(events.Cancel)
	return d, dashboard, d.dashboardHandler(dashboard), events
}

func rereadsAsked(t *testing.T, events *eventFollower) int {
	t.Helper()
	select {
	case <-events.Wake:
	case <-time.After(15 * time.Second):
		t.Fatal("no event told the apps to read the built overview")
	}
	published, _ := events.read()
	asked := 0
	for _, event := range published {
		if event.Type == "state.changed" && event.EntityID == "" {
			asked++
		}
	}
	return asked
}

func buildsStarted(dashboard *dashboardServer) uint64 {
	dashboard.builds.mu.Lock()
	defer dashboard.builds.mu.Unlock()
	return dashboard.builds.round
}

func TestAfterARestartTheSavedOverviewAnswersAtOnceAndOneEventAsksForTheBuiltOne(t *testing.T) {
	d, dashboard, restarted, events := restartWithSavedOverview(t, time.Minute)
	d.catalogView.mu.Lock()
	release := sync.OnceFunc(d.catalogView.mu.Unlock)
	defer release()
	for _, path := range []string{"/api/v1/snapshot", "/api/v1/snapshot?sessions=none", "/api/v1/snapshot"} {
		asked := time.Now()
		if !readSavedViews(t, getSnapshot(t, restarted, path, "")).stale() {
			t.Fatalf("%s is not marked stale while its build is held", path)
		}
		if took := time.Since(asked); took >= dashboardStaleWait {
			t.Fatalf("%s took %s; want the saved overview without the wait for a build", path, took)
		}
	}
	release()
	if asked := rereadsAsked(t, events); asked != 1 {
		t.Fatalf("%d events asked for a reread; want 1", asked)
	}
	started := buildsStarted(dashboard)
	if readSavedViews(t, getSnapshot(t, restarted, "/api/v1/snapshot", "")).stale() || buildsStarted(dashboard) != started {
		t.Fatal("the read the event asked for was not answered from the overview just built")
	}
}

func TestAnAppThatFollowsOnlyAfterTheBuildStillGetsTheEventThatAsksForIt(t *testing.T) {
	d, _, restarted, events := restartWithSavedOverview(t, time.Minute)
	d.catalogView.mu.Lock()
	release := sync.OnceFunc(d.catalogView.mu.Unlock)
	defer release()
	var saved struct {
		EventCursor uint64 `json:"eventCursor"`
	}
	response := getSnapshot(t, restarted, "/api/v1/snapshot", "")
	if err := json.Unmarshal(response.Body.Bytes(), &saved); err != nil || !readSavedViews(t, response).stale() || saved.EventCursor == 0 {
		t.Fatalf("saved overview: cursor=%d err=%v; want a stale one with the cursor of its own build", saved.EventCursor, err)
	}
	release()
	rereadsAsked(t, events)

	server := httptest.NewServer(restarted)
	defer server.Close()
	ctx, cancel := context.WithTimeout(t.Context(), 15*time.Second)
	defer cancel()
	request, err := http.NewRequestWithContext(ctx, http.MethodGet, fmt.Sprintf("%s/api/v1/events?after=%d", server.URL, saved.EventCursor), nil)
	if err != nil {
		t.Fatal(err)
	}
	request.Header.Set("Authorization", "Bearer secret")
	stream, err := server.Client().Do(request)
	if err != nil {
		t.Fatal(err)
	}
	defer stream.Body.Close()
	lines := bufio.NewScanner(stream.Body)
	for lines.Scan() {
		if lines.Text() == "event: state.changed" {
			return
		}
	}
	t.Fatalf("following from the saved overview's cursor never gave the event published before the app followed: %v", lines.Err())
}

func TestAfterARestartAFreshReadWaitsForItsBuild(t *testing.T) {
	d, dashboard, restarted, _ := restartWithSavedOverview(t, time.Minute)
	d.catalogView.mu.Lock()
	release := sync.OnceFunc(d.catalogView.mu.Unlock)
	defer release()
	answered := make(chan struct{})
	go func() {
		defer close(answered)
		getSnapshot(t, restarted, "/api/v1/snapshot?fresh=1", "")
	}()
	testkit.Eventually(t, "the fresh read to start its build", 15*time.Second, func() bool { return buildsStarted(dashboard) > 0 })
	select {
	case <-answered:
		t.Fatal("a fresh read was answered without waiting for its build")
	case <-time.After(dashboardStaleWait / 4):
	}
	release()
	<-answered
}

func TestAfterALongStopTheOverviewWaitsForItsBuild(t *testing.T) {
	d, _, restarted, events := restartWithSavedOverview(t, 2*savedOverviewLife)
	d.catalogView.mu.Lock()
	release := sync.OnceFunc(d.catalogView.mu.Unlock)
	defer release()
	asked := time.Now()
	if !readSavedViews(t, getSnapshot(t, restarted, "/api/v1/snapshot", "")).stale() {
		t.Fatal("the overview is not marked stale while its build is held")
	}
	if took := time.Since(asked); took < dashboardStaleWait {
		t.Fatalf("an overview built %s before the start was given after %s; want the wait for a new one", 2*savedOverviewLife, took)
	}
	release()
	if asked := rereadsAsked(t, events); asked != 1 {
		t.Fatalf("%d events asked for a reread; want 1", asked)
	}
}

func TestTheRereadIsStillAskedForOnceABuildSucceedsAfterOneFailed(t *testing.T) {
	_, dashboard, restarted, events := restartWithSavedOverview(t, time.Minute)
	home, err := os.UserHomeDir()
	if err != nil {
		t.Fatal(err)
	}
	config := filepath.Join(home, ".agenthail", "dashboard.json")
	kept, keptErr := os.ReadFile(config)
	if err := os.WriteFile(config, []byte("{"), 0o600); err != nil {
		t.Fatal(err)
	}
	read := func() bool {
		return readSavedViews(t, getSnapshot(t, restarted, "/api/v1/snapshot", "")).stale()
	}
	if !read() {
		t.Fatal("the read is not marked stale while no build can succeed")
	}
	testkit.Eventually(t, "the build to fail", 15*time.Second, func() bool {
		dashboard.builds.mu.Lock()
		defer dashboard.builds.mu.Unlock()
		return dashboard.builds.failed > 0
	})
	if !read() {
		t.Fatal("the read after the failed build is not marked stale")
	}
	if keptErr == nil {
		err = os.WriteFile(config, kept, 0o600)
	} else {
		err = os.Remove(config)
	}
	if err != nil {
		t.Fatal(err)
	}
	testkit.Eventually(t, "a later read to be current", 15*time.Second, func() bool { return !read() })
	if asked := rereadsAsked(t, events); asked != 1 {
		t.Fatalf("%d events asked for a reread; want 1", asked)
	}
}

func TestAnUpdatedDaemonAnswersFromTheViewsTheBuildBeforeItSaved(t *testing.T) {
	d, _, _, before, handler, _ := baseFixture(t)
	d.SetBuild(buildinfo.Identity{Version: "v0.0.1", Revision: "before"})
	for _, path := range firstReads {
		getSnapshot(t, handler, path, "")
	}
	d.saveViews(before)
	d.SetBuild(buildinfo.Identity{Version: "v0.0.2", Revision: "after"})
	restarted := d.dashboardHandler(restart(d))
	for name, response := range firstReadsBeforeAnyBuild(t, d, restarted) {
		if !readSavedViews(t, response).stale() {
			t.Fatalf("the %s after an update was built; want the saved one, marked stale", name)
		}
	}
}

func listPath(scope string) string {
	return "/api/v1/snapshot?scope=" + scope + "&members=1&limit=200"
}

func TestAfterARestartOnlyTheSavedListsAnAppAsksForAreBuilt(t *testing.T) {
	d, _, _, before, handler, _ := baseFixture(t)
	for _, scope := range []string{"current", "recent", "all", "archived"} {
		getSnapshot(t, handler, listPath(scope), "")
	}
	d.saveViews(before)
	restarted := d.dashboardHandler(restart(d))
	var mu sync.Mutex
	var built []string
	d.presentation.building = func(scope string) {
		mu.Lock()
		defer mu.Unlock()
		built = append(built, scope)
	}
	discovered := make(chan struct{})
	go afterFirstOverview(t.Context(), d.buildFirstOverview(t.Context()), func(context.Context) { close(discovered) })
	select {
	case <-discovered:
	case <-time.After(15 * time.Second):
		t.Fatal("discovery did not start once the overview was built")
	}
	if !readSavedViews(t, getSnapshot(t, restarted, listPath("all"), "")).stale() {
		t.Fatal("the first read of a saved list waited for its build")
	}
	testkit.Eventually(t, "the list asked for to be current", 15*time.Second, func() bool {
		return !readSavedViews(t, getSnapshot(t, restarted, listPath("all"), "")).stale()
	})
	mu.Lock()
	defer mu.Unlock()
	if slices.ContainsFunc(built, func(scope string) bool { return scope != "all" }) || len(built) == 0 {
		t.Fatalf("built %v; want only the list asked for", built)
	}
}

func TestAListAskedForAsTheSavedOnesExpireIsAnswered(t *testing.T) {
	d, _, _, before, handler, _ := baseFixture(t)
	getSnapshot(t, handler, listPath("current"), "")
	d.saveViews(before)
	saved, err := os.ReadFile(savedViewsPath())
	if err != nil {
		t.Fatal(err)
	}
	start := func(t *testing.T) http.Handler {
		if err := os.WriteFile(savedViewsPath(), saved, 0o600); err != nil {
			t.Fatal(err)
		}
		after := restart(d)
		t.Cleanup(after.stopWork)
		return d.dashboardHandler(after)
	}
	read := func(t *testing.T, handler http.Handler) savedViewsRead {
		list := readSavedViews(t, getSnapshot(t, handler, listPath("current"), ""))
		if len(list.Sessions) == 0 {
			t.Fatal("the list came back empty")
		}
		return list
	}
	t.Run("expired first", func(t *testing.T) {
		life := savedListsLife
		savedListsLife = time.Millisecond
		defer func() { savedListsLife = life }()
		restarted := start(t)
		testkit.Eventually(t, "the saved list to expire", 15*time.Second, func() bool {
			d.savedPages.Lock()
			defer d.savedPages.Unlock()
			return len(d.savedPages.restored) == 0
		})
		if read(t, restarted).stale() {
			t.Fatal("an expired saved list was served")
		}
	})
	t.Run("asked for first", func(t *testing.T) {
		release := make(chan struct{})
		d.presentation.building = func(string) { <-release }
		restarted := start(t)
		if !read(t, restarted).stale() {
			t.Fatal("the first read waited for its build")
		}
		d.savedPages.dropUnasked()
		if !read(t, restarted).stale() {
			t.Fatal("a read during the build did not get the saved list")
		}
		close(release)
		testkit.Eventually(t, "the list to be current", 15*time.Second, func() bool { return !read(t, restarted).stale() })
	})
	t.Run("together", func(t *testing.T) {
		d.presentation.building = nil
		for range 40 {
			restarted := start(t)
			var both sync.WaitGroup
			both.Go(func() { d.savedPages.dropUnasked() })
			response := getSnapshot(t, restarted, listPath("current"), "")
			both.Wait()
			if list := readSavedViews(t, response); len(list.Sessions) == 0 {
				t.Fatal("the list came back empty")
			}
		}
	})
}

func TestSearchesAreNeitherSavedNorRestored(t *testing.T) {
	d, _, _, before, handler, _ := baseFixture(t)
	search := listPath("current") + "&q=from"
	getSnapshot(t, handler, search, "")
	getSnapshot(t, handler, listPath("current"), "")
	d.saveViews(before)
	data, err := os.ReadFile(savedViewsPath())
	if err != nil {
		t.Fatal(err)
	}
	var saved savedViews
	if err := json.Unmarshal(data, &saved); err != nil {
		t.Fatal(err)
	}
	if len(saved.Pages) != 1 || saved.Pages[0].Request.Filters.Query != "" {
		t.Fatalf("saved %d lists; want the one that is no search", len(saved.Pages))
	}
	older := saved.Pages[0]
	older.Request.Filters.Query = "from"
	saved.Pages = append(saved.Pages, older)
	if data, err = json.Marshal(saved); err == nil {
		err = os.WriteFile(savedViewsPath(), data, 0o600)
	}
	if err != nil {
		t.Fatal(err)
	}
	restarted := d.dashboardHandler(restart(d))
	if readSavedViews(t, getSnapshot(t, restarted, search, "")).stale() {
		t.Fatal("a search an older build saved was restored")
	}
	if !readSavedViews(t, getSnapshot(t, restarted, listPath("current"), "")).stale() {
		t.Fatal("the saved list was not restored next to the search")
	}
}

func TestTheSavedViewFormatFollowsEveryFieldTheAppsRead(t *testing.T) {
	if _, err := savedViewsFormat(); err != nil {
		t.Fatal(err)
	}
	type row struct {
		Name string `json:"name"`
	}
	type renamed struct {
		Name string `json:"title"`
	}
	type retyped struct {
		Name []string `json:"name"`
	}
	type nested struct {
		Rows map[string][]*row `json:"rows"`
	}
	type nestedRenamed struct {
		Rows map[string][]*renamed `json:"rows"`
	}
	shapes := map[string]string{}
	for name, saved := range map[string]any{"row": row{}, "renamed": renamed{}, "retyped": retyped{}, "nested": nested{}, "nestedRenamed": nestedRenamed{}} {
		shape := &viewShape{seen: map[reflect.Type]bool{}}
		if err := shape.add(reflect.TypeOf(saved), name); err != nil {
			t.Fatal(err)
		}
		if other, taken := shapes[shape.text.String()]; taken {
			t.Fatalf("%s and %s have one shape", name, other)
		}
		shapes[shape.text.String()] = name
	}
	type untyped struct {
		Value any `json:"value"`
	}
	type encoded struct {
		Level slog.Level `json:"level"`
	}
	for _, opaque := range []reflect.Type{reflect.TypeFor[untyped](), reflect.TypeFor[encoded]()} {
		if err := (&viewShape{seen: map[reflect.Type]bool{}}).add(opaque, opaque.Name()); err == nil {
			t.Fatalf("%s, whose JSON its type does not say, was given a shape", opaque)
		}
	}
}

func TestSavedViewsThatDoNotFitThisDaemonAreIgnored(t *testing.T) {
	rewrite := func(edit func(saved map[string]any)) func(t *testing.T) {
		return func(t *testing.T) {
			var saved map[string]any
			data, err := os.ReadFile(savedViewsPath())
			if err == nil {
				err = json.Unmarshal(data, &saved)
			}
			if err != nil {
				t.Fatal(err)
			}
			edit(saved)
			data, _ = json.Marshal(saved)
			if err := os.WriteFile(savedViewsPath(), data, 0o600); err != nil {
				t.Fatal(err)
			}
		}
	}
	otherCatalog := func(saved map[string]any) {
		saved["overview"].(map[string]any)["hostEpoch"] = "another-catalog"
		for _, page := range saved["pages"].([]any) {
			page.(map[string]any)["snapshot"].(map[string]any)["hostEpoch"] = "another-catalog"
		}
	}
	logs := map[string]string{"another view format": "another view format", "another host": "another host", "another catalog": "another catalog"}
	for name, spoil := range map[string]func(t *testing.T){
		"unreadable": func(t *testing.T) {
			if err := os.WriteFile(savedViewsPath(), []byte("{not json"), 0o600); err != nil {
				t.Fatal(err)
			}
		},
		"another view format": rewrite(func(saved map[string]any) { saved["format"] = "elsewhere" }),
		"a build that named itself and no format": rewrite(func(saved map[string]any) {
			delete(saved, "format")
			saved["build"] = map[string]any{"version": "v0.0.1", "revision": "elsewhere"}
		}),
		"another host":    rewrite(func(saved map[string]any) { saved["hostId"] = "h-elsewhere" }),
		"another catalog": rewrite(otherCatalog),
	} {
		t.Run(name, func(t *testing.T) {
			d, _, _, before, handler, _ := baseFixture(t)
			for _, path := range firstReads {
				getSnapshot(t, handler, path, "")
			}
			d.saveViews(before)
			spoil(t)
			logged := captureLog(d)
			restarted := d.dashboardHandler(restart(d))
			if !strings.Contains(logged.String(), logs[name]) {
				t.Fatalf("the log does not say why: %s", logged)
			}
			for read, path := range firstReads {
				if readSavedViews(t, getSnapshot(t, restarted, path, "")).stale() {
					t.Fatalf("the %s came from saved views that do not fit this daemon; want it built", read)
				}
			}
		})
	}
}

func TestTheDashboardStopsOnlyOnceTheBuildsItStartedHaveEnded(t *testing.T) {
	d, _, _, before, handler, _ := baseFixture(t)
	getSnapshot(t, handler, firstReads["current sessions"], "")
	d.saveViews(before)

	after := restart(d)
	ctx, cancel := context.WithCancelCause(context.Background())
	after.ctx, after.cancel, after.server = ctx, cancel, httpdrain.New(&http.Server{})
	reached := make(chan struct{}, 1)
	d.presentation.building = func(string) {
		select {
		case reached <- struct{}{}:
		default:
		}
		<-ctx.Done()
	}
	t.Cleanup(func() { d.presentation.building = nil })
	if !readSavedViews(t, getSnapshot(t, d.dashboardHandler(after), firstReads["current sessions"], "")).stale() {
		t.Fatal("the first page after the restart was built; want the saved one while its build runs")
	}
	<-reached
	if held := after.shutdown(testStopGrace); len(held) != 0 {
		t.Fatalf("held=%+v", held)
	}
	d.savedPages.Lock()
	warming := len(d.savedPages.warming)
	d.savedPages.Unlock()
	if warming != 0 {
		t.Fatal("the dashboard stopped while the build of a saved page still ran; want shutdown to end it first")
	}
}
