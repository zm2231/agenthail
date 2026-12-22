package registry

import (
	"fmt"
	"path/filepath"
	"testing"
	"time"
)

func appendCatalogTestEvents(t *testing.T, r *Registry, events ...CatalogEvent) uint64 {
	t.Helper()
	tx, err := r.db.Begin()
	if err != nil {
		t.Fatal(err)
	}
	defer tx.Rollback()
	var last uint64
	for _, event := range events {
		if event.Payload == nil {
			event.Payload = []byte(`{}`)
		}
		stored, created, err := r.AppendCatalogEventTx(tx, event)
		if err != nil || !created {
			t.Fatalf("append %s: created=%v err=%v", event.DedupeKey, created, err)
		}
		last = stored.Seq
	}
	if err := tx.Commit(); err != nil {
		t.Fatal(err)
	}
	return last
}

func fillCatalogTail(prefix string, count int) []CatalogEvent {
	events := make([]CatalogEvent, count)
	for i := range events {
		events[i] = CatalogEvent{DedupeKey: fmt.Sprintf("%s:%d", prefix, i), Type: "session.upserted", EntityID: "busy"}
	}
	return events
}

func catalogKeysAfter(t *testing.T, r *Registry, after uint64, limit int) ([]string, CatalogEventWindow) {
	t.Helper()
	window, err := r.CatalogEventsAfter(after, limit)
	if err != nil {
		t.Fatal(err)
	}
	keys := []string{}
	for _, event := range window.Events {
		keys = append(keys, event.DedupeKey)
	}
	return keys, window
}

func TestACursorPastTheNewestEventsReplaysEachSessionsLastRowAndEveryOtherEvent(t *testing.T) {
	r := openTestRegistry(t)
	start := appendCatalogTestEvents(t, r, CatalogEvent{DedupeKey: "start", Type: "surface.health", EntityID: "codex"})
	appendCatalogTestEvents(t, r,
		CatalogEvent{DedupeKey: "a1", Type: "session.upserted", EntityID: "a"},
		CatalogEvent{DedupeKey: "a queued", Type: "session.queue", EntityID: "a"},
		CatalogEvent{DedupeKey: "b1", Type: "session.upserted", EntityID: "b"},
		CatalogEvent{DedupeKey: "b removed", Type: "session.removed", EntityID: "b"},
		CatalogEvent{DedupeKey: "a2", Type: "session.upserted", EntityID: "a"},
	)
	latest := appendCatalogTestEvents(t, r, fillCatalogTail("tail", catalogEventRetention)...)

	keys, window := catalogKeysAfter(t, r, start, 5)
	if want := []string{"a queued", "b1", "b removed", "a2", "tail:0"}; window.Gap || !window.Collapsed || fmt.Sprint(keys) != fmt.Sprint(want) {
		t.Fatalf("replayed %q gap=%v collapsed=%v, want %q", keys, window.Gap, window.Collapsed, want)
	}
	if _, window := catalogKeysAfter(t, r, latest-catalogEventRetention, 1); window.Gap || window.Collapsed {
		t.Fatalf("the newest events are not whole: %+v", window)
	}
	if _, window := catalogKeysAfter(t, r, latest+1, 1); !window.Gap {
		t.Fatal("a cursor ahead of the journal found no gap")
	}
}

func TestEventsPastTheNewestExpireByAgeAFewPerAppendAndOlderCursorsFindAGap(t *testing.T) {
	r := openTestRegistry(t)
	old := time.Now().Add(-catalogEventAge - time.Hour)
	expired := make([]CatalogEvent, catalogEventExpiry+10)
	for i := range expired {
		expired[i] = CatalogEvent{DedupeKey: fmt.Sprintf("old:%d", i), Type: "decisions.changed", CreatedAt: old}
	}
	lastOld := appendCatalogTestEvents(t, r, expired...)
	kept := appendCatalogTestEvents(t, r, CatalogEvent{DedupeKey: "recent", Type: "decisions.changed"})
	if keys, window := catalogKeysAfter(t, r, 0, 1); window.Gap || fmt.Sprint(keys) != "[old:0]" {
		t.Fatalf("the newest events expired by age: %q %+v", keys, window)
	}
	appendCatalogTestEvents(t, r, fillCatalogTail("tail", catalogEventRetention)...)

	if _, window := catalogKeysAfter(t, r, lastOld-1, 1); !window.Gap || window.EarliestSeq != lastOld+1 {
		t.Fatalf("a cursor before an expired event found no gap: %+v", window)
	}
	if keys, window := catalogKeysAfter(t, r, lastOld, 1); window.Gap || window.Events[0].Seq != kept || keys[0] != "recent" {
		t.Fatalf("the cursor at the last expired event read %q %+v", keys, window)
	}

	bulk := make([]CatalogEvent, 3*catalogEventExpiry)
	for i := range bulk {
		bulk[i] = CatalogEvent{DedupeKey: fmt.Sprintf("bulk:%d", i), Type: "decisions.changed"}
	}
	appendCatalogTestEvents(t, r, bulk...)
	appendCatalogTestEvents(t, r, fillCatalogTail("more", catalogEventRetention)...)
	count := func() (events int) {
		t.Helper()
		if err := r.db.QueryRow(`SELECT COUNT(*) FROM catalog_events`).Scan(&events); err != nil {
			t.Fatal(err)
		}
		return events
	}
	if _, err := r.db.Exec(`UPDATE catalog_events SET created_at=?`, formatTimestamp(old)); err != nil {
		t.Fatal(err)
	}
	before := count()
	appendCatalogTestEvents(t, r, CatalogEvent{DedupeKey: "after a long idle", Type: "decisions.changed"})
	if dropped := before + 1 - count(); dropped < 1 || dropped > catalogEventExpiry+1 {
		t.Fatalf("one append dropped %d events, want at most %d expired ones", dropped, catalogEventExpiry)
	}
}

func TestEventsTheQueueWritesItselfAreTrimmedByTheNextAppend(t *testing.T) {
	r := openTestRegistry(t)
	start := appendCatalogTestEvents(t, r,
		CatalogEvent{DedupeKey: "a1", Type: "session.upserted", EntityID: "a", CreatedAt: time.Now().Add(-catalogEventAge - time.Hour)},
		CatalogEvent{DedupeKey: "a2", Type: "session.upserted", EntityID: "a", CreatedAt: time.Now().Add(-catalogEventAge - time.Hour)},
	)
	write := func(name string, count int, at time.Time) {
		t.Helper()
		if _, err := r.db.Exec(`WITH RECURSIVE k(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM k WHERE n<?) INSERT INTO catalog_events(dedupe_key,type,entity_id,payload,created_at) SELECT ?||n,'session.queue','a','{}',? FROM k`, count, name, formatTimestamp(at)); err != nil {
			t.Fatal(err)
		}
	}
	write("old", 10, time.Now().Add(-catalogEventAge-time.Hour))
	write("new", catalogEventRetention, time.Now())
	appendCatalogTestEvents(t, r, CatalogEvent{DedupeKey: "next", Type: "decisions.changed"})

	if _, window := catalogKeysAfter(t, r, start+9, 1); !window.Gap || !window.Collapsed {
		t.Fatalf("a cursor before an expired queue event read %+v, want a gap", window)
	}
	if keys, window := catalogKeysAfter(t, r, start+10, 1); window.Gap || fmt.Sprint(keys) != "[new1]" {
		t.Fatalf("the cursor at the last expired queue event read %q %+v", keys, window)
	}
}

func TestAnUpgradedJournalKeepsItsEventsAndItsGap(t *testing.T) {
	path := filepath.Join(t.TempDir(), "registry.db")
	r, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	appendCatalogTestEvents(t, r, fillCatalogTail("before", 10)...)
	for _, statement := range []string{
		`DELETE FROM catalog_events WHERE seq<=4`,
		`DROP INDEX catalog_events_upserts`,
		`ALTER TABLE catalog_state DROP COLUMN events_expired_seq`,
		`ALTER TABLE catalog_state DROP COLUMN events_collapsed_seq`,
		`DELETE FROM schema_migrations WHERE name='2026-12-22-a-phone-asleep-keeps-its-place'`,
	} {
		if _, err := r.db.Exec(statement); err != nil {
			t.Fatalf("%s: %v", statement, err)
		}
	}
	if err := r.Close(); err != nil {
		t.Fatal(err)
	}
	if r, err = Open(path); err != nil {
		t.Fatal(err)
	}
	defer r.Close()
	if keys, window := catalogKeysAfter(t, r, 4, 10); window.Gap || window.Collapsed || len(keys) != 6 {
		t.Fatalf("after the upgrade the oldest kept cursor read %q %+v", keys, window)
	}
	if _, window := catalogKeysAfter(t, r, 3, 10); !window.Gap {
		t.Fatal("a cursor lost before the upgrade found no gap")
	}
}
