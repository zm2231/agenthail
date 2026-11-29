package cli

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"net/http"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/sse"
	"github.com/zm2231/agenthail/internal/surface"
)

type streamFrame struct {
	Type     string          `json:"type"`
	EntityID string          `json:"entityId"`
	Data     json.RawMessage `json:"data"`
}

func followStream(t *testing.T, client *daemonAPIClient, path string) <-chan streamFrame {
	t.Helper()
	ctx, cancel := context.WithCancel(context.Background())
	t.Cleanup(cancel)
	request, err := http.NewRequestWithContext(ctx, http.MethodGet, client.baseURL+path, nil)
	if err != nil {
		t.Fatal(err)
	}
	request.Header.Set("Authorization", "Bearer "+client.token)
	request.Header.Set("Accept", "text/event-stream")
	response, err := client.httpClient.Do(request)
	if err != nil {
		t.Fatal(err)
	}
	if response.StatusCode != http.StatusOK {
		response.Body.Close()
		t.Fatalf("%s status=%d", path, response.StatusCode)
	}
	frames := make(chan streamFrame, 256)
	go func() {
		defer response.Body.Close()
		defer close(frames)
		reader := sse.NewReader(response.Body)
		for {
			event, err := reader.Next()
			if err != nil {
				return
			}
			if !event.HasData {
				continue
			}
			var frame streamFrame
			if json.Unmarshal([]byte(event.Data), &frame) == nil {
				select {
				case frames <- frame:
				case <-ctx.Done():
					return
				}
			}
		}
	}()
	return frames
}

func awaitFrame(t *testing.T, frames <-chan streamFrame, what string, match func(streamFrame) bool) {
	t.Helper()
	deadline := time.After(10 * time.Second)
	for {
		select {
		case frame, ok := <-frames:
			if !ok {
				t.Fatalf("the stream ended before %s", what)
			}
			if match(frame) {
				return
			}
		case <-deadline:
			t.Fatalf("no %s within 10s", what)
		}
	}
}

func catalogAlias(frame streamFrame, sessionID string) (string, bool) {
	if frame.Type != "session.upserted" {
		return "", false
	}
	var data struct {
		Session struct {
			ID    string `json:"id"`
			Alias string `json:"alias"`
		} `json:"session"`
	}
	if json.Unmarshal(frame.Data, &data) != nil || data.Session.ID != sessionID {
		return "", false
	}
	return data.Session.Alias, true
}

func aliasChanged(sessionID string) func(streamFrame) bool {
	return func(frame streamFrame) bool {
		var data struct {
			Action string `json:"action"`
		}
		return frame.Type == "state.changed" && frame.EntityID == sessionID && json.Unmarshal(frame.Data, &data) == nil && data.Action == "alias"
	}
}

func TestIdentifyAndIdentifyRmReachOpenAppsOnBothStreams(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	session := surface.Session{ID: "alpha", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexAppServer, Transport: "app-server", Name: "Builder", Status: surface.StatusIdle, LastActive: time.Now()}
	fake := &cliSurface{kind: surface.KindCodex, sessions: map[string]surface.Session{"alpha": session}, listed: []surface.Session{session}, caps: surface.Capabilities{Send: true}}
	app, store := cliFixture(t, fake)
	serveAppDaemon(t, app, store, []surface.Surface{fake})
	client, err := app.daemonAPI()
	if err != nil {
		t.Fatal(err)
	}
	catalog := followStream(t, client, "/api/v1/catalog-events")
	awaitFrame(t, catalog, "catalog row for the session", func(frame streamFrame) bool {
		_, found := catalogAlias(frame, "alpha")
		return found
	})
	events := followStream(t, client, "/api/v1/events")

	if _, err := captureStdout(t, func() error { return app.Run([]string{"identify", "codex:alpha", "shipper"}) }); err != nil {
		t.Fatal(err)
	}
	awaitFrame(t, events, "event for the rename", aliasChanged("alpha"))
	awaitFrame(t, catalog, "catalog row named @shipper", func(frame streamFrame) bool {
		alias, found := catalogAlias(frame, "alpha")
		return found && alias == "shipper"
	})

	if _, err := captureStdout(t, func() error { return app.Run([]string{"identify", "rm", "@shipper"}) }); err != nil {
		t.Fatal(err)
	}
	awaitFrame(t, events, "event for the removal", aliasChanged("alpha"))
	awaitFrame(t, catalog, "catalog row with no name", func(frame streamFrame) bool {
		alias, found := catalogAlias(frame, "alpha")
		return found && alias == ""
	})
	if _, err := store.LookupAlias("shipper"); !errors.Is(err, sql.ErrNoRows) {
		t.Fatalf("@shipper still names a session: err=%v", err)
	}
}

func TestANewLeadsNameReachesTheCatalogStreamAtOnce(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	dir := mustEvalSymlinks(t, t.TempDir())
	session := surface.Session{ID: "alpha", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexAppServer, Transport: "app-server", Name: "Builder", Cwd: dir, Status: surface.StatusIdle, LastActive: time.Now()}
	fake := &cliSurface{kind: surface.KindCodex, sessions: map[string]surface.Session{"alpha": session}, listed: []surface.Session{session}, caps: surface.Capabilities{Send: true}}
	app, store := cliFixture(t, fake)
	if _, err := store.AddProject(registry.ProjectRecord{ID: "project-widget", WorkspaceRoot: dir, Title: "widget", Added: true}, ""); err != nil {
		t.Fatal(err)
	}
	serveAppDaemon(t, app, store, []surface.Surface{fake})
	client, err := app.daemonAPI()
	if err != nil {
		t.Fatal(err)
	}
	catalog := followStream(t, client, "/api/v1/catalog-events")
	awaitFrame(t, catalog, "catalog row for the session", func(frame streamFrame) bool {
		_, found := catalogAlias(frame, "alpha")
		return found
	})
	if _, err := captureStdout(t, func() error { return app.Run([]string{"coordinator", "set", "codex:alpha"}) }); err != nil {
		t.Fatal(err)
	}
	awaitFrame(t, catalog, "catalog row named @widget-lead", func(frame streamFrame) bool {
		alias, found := catalogAlias(frame, "alpha")
		return found && alias == "widget-lead"
	})
}

func TestIdentifyWithTheDaemonStoppedRefusesAndChangesNothing(t *testing.T) {
	session := surface.Session{ID: "alpha", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexAppServer, Name: "Builder", Status: surface.StatusIdle}
	fake := &cliSurface{kind: surface.KindCodex, sessions: map[string]surface.Session{"alpha": session}, caps: surface.Capabilities{Send: true}}
	app, store := cliFixture(t, fake)
	app.catalogDaemonRunning = func() bool { return false }
	if _, err := captureStdout(t, func() error { return app.Run([]string{"identify", "codex:alpha", "shipper"}) }); err == nil || !strings.Contains(err.Error(), "agenthail daemon start") {
		t.Fatalf("identify err=%v, want a refusal that names how to start the daemon", err)
	}
	if _, err := store.LookupAlias("shipper"); !errors.Is(err, sql.ErrNoRows) {
		t.Fatalf("identify named the session with no daemon to announce it: err=%v", err)
	}
	if err := store.SetAlias("kept", "alpha"); err != nil {
		t.Fatal(err)
	}
	if _, err := captureStdout(t, func() error { return app.Run([]string{"identify", "rm", "kept"}) }); err == nil || !strings.Contains(err.Error(), "agenthail daemon start") {
		t.Fatalf("identify rm err=%v, want a refusal that names how to start the daemon", err)
	}
	if owner, err := store.LookupAlias("kept"); err != nil || owner != "alpha" {
		t.Fatalf("identify rm with no daemon: owner=%q err=%v, want @kept left on alpha", owner, err)
	}
}
