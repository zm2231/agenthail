package cli

import (
	"encoding/json"
	"fmt"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func stateChanged(entityID, field, value string) func(streamFrame) bool {
	return func(frame streamFrame) bool {
		var data map[string]string
		return frame.Type == "state.changed" && frame.EntityID == entityID && json.Unmarshal(frame.Data, &data) == nil && data[field] == value
	}
}

func TestACLIQueueAndItsCancelReachOpenApps(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	session := surface.Session{ID: "alpha", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexAppServer, Transport: "app-server", Name: "Builder", Status: surface.StatusBusy, LastActive: time.Now()}
	fake := &cliSurface{kind: surface.KindCodex, sessions: map[string]surface.Session{"alpha": session}, listed: []surface.Session{session}, caps: surface.Capabilities{Send: true}}
	app, store := cliFixture(t, fake)
	if err := store.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	serveAppDaemon(t, app, store, []surface.Surface{fake})
	client, err := app.daemonAPI()
	if err != nil {
		t.Fatal(err)
	}
	awaitFrame(t, followStream(t, client, "/api/v1/catalog-events"), "catalog row for the session", func(frame streamFrame) bool {
		_, found := catalogAlias(frame, "alpha")
		return found
	})
	events := followStream(t, client, "/api/v1/events")

	if _, err := captureStdout(t, func() error { return app.Run([]string{"queue", "codex:alpha", "after this turn"}) }); err != nil {
		t.Fatal(err)
	}
	awaitFrame(t, events, "event for the queued message", stateChanged("alpha", "source", "queue"))
	rows, err := store.ListQueue(false, nil)
	if err != nil || len(rows) != 1 || rows[0].Message != "after this turn" {
		t.Fatalf("queue=%v err=%v", rows, err)
	}

	if _, err := captureStdout(t, func() error { return app.Run([]string{"queue", "rm", fmt.Sprint(rows[0].ID)}) }); err != nil {
		t.Fatal(err)
	}
	awaitFrame(t, events, "event for the canceled message", stateChanged("alpha", "source", "queue"))
}

func TestACLIChannelChangeReachesOpenApps(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	session := surface.Session{ID: "alpha", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexAppServer, Transport: "app-server", Name: "Builder", Status: surface.StatusIdle, LastActive: time.Now()}
	fake := &cliSurface{kind: surface.KindCodex, sessions: map[string]surface.Session{"alpha": session}, listed: []surface.Session{session}, caps: surface.Capabilities{Send: true}}
	app, store := cliFixture(t, fake)
	serveAppDaemon(t, app, store, []surface.Surface{fake})
	client, err := app.daemonAPI()
	if err != nil {
		t.Fatal(err)
	}
	events := followStream(t, client, "/api/v1/events")

	output, err := captureStdout(t, func() error { return app.Run([]string{"channel", "create", "crew"}) })
	if err != nil || strings.TrimSpace(output) != "created channel #crew" {
		t.Fatalf("output=%q err=%v", output, err)
	}
	awaitFrame(t, events, "event for the new channel", stateChanged("crew", "action", "channel-create"))
	if _, err := captureStdout(t, func() error { return app.Run([]string{"channel", "add", "crew", "codex:alpha"}) }); err != nil {
		t.Fatal(err)
	}
	awaitFrame(t, events, "event for the new member", stateChanged("crew", "action", "channel-add"))
	if members, err := store.ChannelMembers("crew"); err != nil || len(members) != 1 || members[0] != "alpha" {
		t.Fatalf("members=%v err=%v", members, err)
	}
}

func TestChannelWritesWithTheDaemonStoppedRefuseAndChangeNothing(t *testing.T) {
	app, store := cliFixture(t, &cliSurface{kind: surface.KindCodex})
	app.catalogDaemonRunning = func() bool { return false }
	if _, err := captureStdout(t, func() error { return app.Run([]string{"channel", "create", "crew"}) }); err == nil || !strings.Contains(err.Error(), "agenthail daemon start") {
		t.Fatalf("err=%v, want a refusal that names how to start the daemon", err)
	}
	if channels, err := store.ListChannels(); err != nil || len(channels) != 0 {
		t.Fatalf("channels=%v err=%v", channels, err)
	}
}

func noFrame(t *testing.T, frames <-chan streamFrame, what string, within time.Duration, match func(streamFrame) bool) {
	t.Helper()
	deadline := time.After(within)
	for {
		select {
		case frame, ok := <-frames:
			if !ok {
				t.Fatalf("the stream ended while checking for no %s", what)
			}
			if match(frame) {
				t.Fatalf("unexpected %s: %+v", what, frame)
			}
		case <-deadline:
			return
		}
	}
}

func TestEveryQueueChangeReachesOpenAppsOnceAndAQueueFromBeforeStartDoesNot(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	session := surface.Session{ID: "alpha", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexAppServer, Transport: "app-server", Name: "Builder", Status: surface.StatusBusy, LastActive: time.Now()}
	fake := &cliSurface{kind: surface.KindCodex, sessions: map[string]surface.Session{"alpha": session}, listed: []surface.Session{session}, caps: surface.Capabilities{Send: true}}
	app, store := cliFixture(t, fake)
	if err := store.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	id, err := store.QueueMessageWithKey("alpha", "queued before the daemon started", "before-start")
	if err != nil {
		t.Fatal(err)
	}
	serveAppDaemon(t, app, store, []surface.Surface{fake})
	client, err := app.daemonAPI()
	if err != nil {
		t.Fatal(err)
	}
	events := followStream(t, client, "/api/v1/events")
	queued := stateChanged("alpha", "source", "queue")
	noFrame(t, events, "event for a message queued before start", 2500*time.Millisecond, queued)

	steps := []struct {
		name string
		run  func() error
	}{
		{"a delivery claiming it", func() error { _, err := store.ClaimNextMessage("alpha", time.Now()); return err }},
		{"its delivery failing", func() error { return store.DeadLetterMessage(id, nil) }},
		{"a retry", func() error { return store.RetryMessage(id) }},
		{"a cancel by its key", func() error { _, err := store.CancelPendingByKey("before-start"); return err }},
	}
	for _, step := range steps {
		if err := step.run(); err != nil {
			t.Fatalf("%s: %v", step.name, err)
		}
		awaitFrame(t, events, "event for "+step.name, queued)
		noFrame(t, events, "second event for "+step.name, 1500*time.Millisecond, queued)
	}
}

func TestADeliveryAnotherProcessSettlesReachesOpenApps(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	session := surface.Session{ID: "alpha", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexAppServer, Transport: "app-server", Name: "Builder", Status: surface.StatusBusy, LastActive: time.Now()}
	fake := &cliSurface{kind: surface.KindCodex, sessions: map[string]surface.Session{"alpha": session}, listed: []surface.Session{session}, caps: surface.Capabilities{Send: true}}
	app, store := cliFixture(t, fake)
	for _, s := range []surface.Session{session, {ID: "sender", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexAppServer}} {
		if err := store.RecordObservedSession(s); err != nil {
			t.Fatal(err)
		}
	}
	intent, err := store.RecordDeliveryIntent(registry.DeliveryIntentInput{SenderSessionID: "sender", TargetSessionID: "alpha", Status: registry.DeliveryIntentSubmitted, Evidence: surface.EvidenceSubmitted})
	if err != nil {
		t.Fatal(err)
	}
	serveAppDaemon(t, app, store, []surface.Surface{fake})
	client, err := app.daemonAPI()
	if err != nil {
		t.Fatal(err)
	}
	awaitFrame(t, followStream(t, client, "/api/v1/catalog-events"), "catalog row for the session", func(frame streamFrame) bool {
		_, found := catalogAlias(frame, "alpha")
		return found
	})
	events := followStream(t, client, "/api/v1/events")
	delivery := stateChanged("alpha", "source", "delivery")
	if _, err := store.MarkDeliveryIntentSent(intent.ID, "turn-taken", surface.EvidenceTransportAccepted); err != nil {
		t.Fatal(err)
	}
	awaitFrame(t, events, "event for the sent delivery", delivery)
	if _, err := store.ReconcileDeliveryIntent("alpha", "turn-taken"); err != nil {
		t.Fatal(err)
	}
	awaitFrame(t, events, "event for the delivered delivery", delivery)
}
