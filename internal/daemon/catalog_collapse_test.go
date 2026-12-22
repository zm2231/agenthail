package daemon

import (
	"bufio"
	"context"
	"database/sql"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"slices"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
)

func publishCatalogTestEvents(t *testing.T, d *Daemon, events ...registry.CatalogEvent) uint64 {
	t.Helper()
	var last uint64
	for _, event := range events {
		event.DedupeKey = fmt.Sprintf("%s:%s:%d", event.Type, event.EntityID, time.Now().UnixNano())
		stored, created, err := d.catalog.publish(event)
		if err != nil || !created {
			t.Fatalf("publish: created=%v err=%v", created, err)
		}
		last = stored.Seq
	}
	return last
}

func finishedTurn(id, turn string) registry.CatalogEvent {
	return registry.CatalogEvent{Type: "session.upserted", EntityID: id, Payload: fmt.Appendf(nil, `{"session":{"id":%q,"surface":"codex","status":"idle","turnCompletion":{"turnId":%q,"outcome":"finished","at":"2026-12-22T10:00:00Z"}}}`, id, turn)}
}

func TestAResumedMirrorSeesEveryFinishedTurnAndADeviceEachSessionsLastRow(t *testing.T) {
	d, store, _, _, _ := daemonFixture(t)
	after := publishCatalogTestEvents(t, d, registry.CatalogEvent{Type: "decisions.changed", Payload: []byte(`{"rev":"r0"}`)})
	latest := publishCatalogTestEvents(t, d,
		finishedTurn("worker", "one"),
		registry.CatalogEvent{Type: "session.queue", EntityID: "worker", Payload: []byte(`{"sessionId":"worker","queueCount":1}`)},
		registry.CatalogEvent{Type: "session.removed", EntityID: "older", Payload: []byte(`{"sessionId":"older","rekeyedTo":"worker"}`)},
		finishedTurn("worker", "two"),
		registry.CatalogEvent{Type: "decisions.changed", Payload: []byte(`{"rev":"r1"}`)},
	)
	server := httptest.NewServer(d.dashboardHandler(&dashboardServer{token: "dashboard-secret"}))
	defer server.Close()
	replay := func(name string, scopes ...string) (types, turns []string) {
		t.Helper()
		pairing, err := store.CreateDevicePairing(name, scopes, time.Minute)
		if err != nil {
			t.Fatal(err)
		}
		_, secret, err := store.CompleteDevicePairing(pairing.Secret, name, "")
		if err != nil {
			t.Fatal(err)
		}
		ctx, cancel := context.WithTimeout(t.Context(), 10*time.Second)
		defer cancel()
		request, err := http.NewRequestWithContext(ctx, http.MethodGet, fmt.Sprintf("%s/api/v1/catalog-events?after=%d", server.URL, after), nil)
		if err != nil {
			t.Fatal(err)
		}
		request.Header.Set("Authorization", "Bearer "+secret)
		response, err := http.DefaultClient.Do(request)
		if err != nil {
			t.Fatal(err)
		}
		defer response.Body.Close()
		reader := bufio.NewReader(response.Body)
		for seq := after; seq < latest; {
			event := receiveCatalogSSE(t, reader)
			if event.Seq <= seq {
				t.Fatalf("sequence %d after %d", event.Seq, seq)
			}
			seq = event.Seq
			types = append(types, event.Type)
			var data struct {
				Session dashboardSession `json:"session"`
			}
			if err := json.Unmarshal(event.Data, &data); err != nil {
				t.Fatal(err)
			}
			if event.Type == "session.upserted" {
				turns = append(turns, data.Session.TurnCompletion.TurnID)
			}
		}
		return types, turns
	}
	if types, turns := replay("Agenthail host", "read", "control", registry.HostScope); !slices.Equal(turns, []string{"one", "two"}) || !slices.Equal(types, []string{"session.upserted", "session.removed", "session.upserted", "decisions.changed"}) {
		t.Fatalf("a resumed mirror got turns %v in %v, want both", turns, types)
	}
	if types, turns := replay("Phone", "read", "control"); !slices.Equal(turns, []string{"two"}) || !slices.Equal(types, []string{"session.removed", "session.upserted", "decisions.changed"}) {
		t.Fatalf("a device got turns %v in %v, want the last row and every other event", turns, types)
	}
}

func TestALaggingWatcherWakesForAChangeTheJournalCollapsed(t *testing.T) {
	d, store, _, _, _ := daemonFixture(t)
	_, latest, err := store.CatalogState()
	if err != nil {
		t.Fatal(err)
	}
	follow := func() *catalogFollower {
		t.Helper()
		_, follower, err := d.catalog.subscribe(latest)
		if err != nil {
			t.Fatal(err)
		}
		t.Cleanup(follower.Cancel)
		return follower
	}
	upsert := func(key, field string) registry.CatalogEvent {
		return registry.CatalogEvent{DedupeKey: key, Type: "session.upserted", EntityID: "worker", Payload: fmt.Appendf(nil, `{"session":{"id":"worker","status":"busy"},"changed":[%q]}`, field)}
	}
	lagging := follow()
	if _, _, err := store.AppendCatalogEvent(upsert("real", "name")); err != nil {
		t.Fatal(err)
	}
	db, err := sql.Open("sqlite", store.Path())
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	tick := upsert("tick", "lastActive")
	if _, err := db.Exec(`WITH RECURSIVE ticks(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM ticks WHERE n<?) INSERT INTO catalog_events(dedupe_key,type,entity_id,payload,created_at) SELECT 'tick:'||n,?,?,?,? FROM ticks`, catalogStreamReplayLimit-1, tick.Type, tick.EntityID, tick.Payload, time.Now().UTC().Format(time.RFC3339Nano)); err != nil {
		t.Fatal(err)
	}
	if _, _, err := store.AppendCatalogEvent(tick); err != nil {
		t.Fatal(err)
	}
	latest++
	keptUp := follow()
	if changed, err := keptUp.changedBeyond(catalogEventIdle); err != nil || changed {
		t.Fatalf("activity alone woke a watcher that kept up: changed=%v err=%v", changed, err)
	}
	if changed, err := lagging.changedBeyond(catalogEventIdle); err != nil || !changed {
		t.Fatalf("the watcher missed a change the journal dropped: changed=%v err=%v", changed, err)
	}
	if changed, err := lagging.changedBeyond(catalogEventIdle); err != nil || changed {
		t.Fatalf("a watcher that caught up woke again: changed=%v err=%v", changed, err)
	}
}
