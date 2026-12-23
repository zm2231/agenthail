package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"io/fs"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"os"
	"reflect"
	"strings"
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
