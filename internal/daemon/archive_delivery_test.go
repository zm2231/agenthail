package daemon

import (
	"context"
	"encoding/json"
	"net/http"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func retireFrom(t *testing.T, d *Daemon, r *registry.Registry, fake *daemonSurface) surface.Session {
	t.Helper()
	from := fake.sessions["from"]
	delete(fake.sessions, "from")
	listed := map[string]struct{}{}
	for id := range fake.sessions {
		listed[id] = struct{}{}
	}
	for range 3 {
		if _, err := r.RecordCatalogDiscovery(fake.Name(), listed, time.Now().UTC(), true, 2); err != nil {
			t.Fatal(err)
		}
	}
	settleCatalog(d)
	if listing, err := r.CatalogListingForEntities([]string{"from"}); err != nil || !listing.Retired["from"] {
		t.Fatalf("the archived session did not retire: %+v %v", listing.Retired, err)
	}
	return from
}

func archivedInStream(t *testing.T, r *registry.Registry, after uint64, sessionID string) []bool {
	t.Helper()
	window, err := r.CatalogEventsAfter(after, 1000)
	if err != nil {
		t.Fatal(err)
	}
	var archived []bool
	for _, event := range window.Events {
		if event.Type != "session.upserted" || event.EntityID != sessionID {
			continue
		}
		var envelope struct {
			Session struct {
				Archived bool `json:"archived"`
			} `json:"session"`
		}
		if err := json.Unmarshal(event.Payload, &envelope); err != nil {
			t.Fatal(err)
		}
		archived = append(archived, envelope.Session.Archived)
	}
	return archived
}

func TestAMessageDeliveredToAnArchivedSessionUnarchivesItOnTheNextPass(t *testing.T) {
	sends := []struct {
		name    string
		deliver func(t *testing.T, d *Daemon, r *registry.Registry)
	}{
		{"the person's reply", func(t *testing.T, d *Daemon, _ *registry.Registry) {
			if response := runDashboardAction(t, d, `{"action":"send","sessionId":"from","message":"fresh reply arrives","author":"person"}`); response.Code != http.StatusOK {
				t.Fatalf("send: %d %s", response.Code, response.Body)
			}
		}},
		{"agenthail send", func(t *testing.T, d *Daemon, _ *registry.Registry) {
			if response := runDashboardAction(t, d, `{"action":"send","sessionId":"from","message":"fresh reply arrives"}`); response.Code != http.StatusOK {
				t.Fatalf("send: %d %s", response.Code, response.Body)
			}
		}},
		{"an agent's send", func(t *testing.T, d *Daemon, _ *registry.Registry) {
			if response := runDashboardAction(t, d, `{"action":"send","sessionId":"from","message":"fresh reply arrives","sourceSessionId":"to"}`); response.Code != http.StatusOK {
				t.Fatalf("send: %d %s", response.Code, response.Body)
			}
		}},
		{"a queued message delivered before any pass", func(t *testing.T, d *Daemon, r *registry.Registry) {
			if _, _, err := r.QueueDeliveryWithIntent("from", "fresh reply arrives", "", surface.SendOptions{SourceSessionID: "to"}); err != nil {
				t.Fatal(err)
			}
			d.scanAndRelay(context.Background())
			if queued, err := r.QueueCounts(); err != nil || queued["from"] != 0 {
				t.Fatalf("the queued message was not delivered: %v %v", queued, err)
			}
		}},
	}
	for _, send := range sends {
		for _, retired := range []bool{false, true} {
			name := send.name + " to a current row"
			if retired {
				name = send.name + " to a retired row"
			}
			t.Run(name, func(t *testing.T) {
				d, r, fake, _ := projectsFixture(t)
				fake.accepted = true
				fake.observations["from"] = &surface.TurnObservation{Status: surface.StatusIdle}
				d.Surfaces = []surface.Surface{closedSurface{fake}}
				archiveFrom(t, d)
				settleCatalog(d)
				if retired {
					fake.sessions["from"] = retireFrom(t, d, r, fake)
				}
				if row := storedProjection(t, r, "from"); !row.Archived {
					t.Fatalf("the session is not archived before the send: %+v", row)
				}
				after := latestCatalogSeq(t, r)

				send.deliver(t, d, r)
				if sent := fake.sentMessages(); len(sent) != 1 || !strings.HasSuffix(sent[0], "fresh reply arrives") {
					t.Fatalf("delivered: %v", sent)
				}
				settleCatalog(d)

				if archive, err := r.ArchiveState(); err != nil {
					t.Fatal(err)
				} else if _, archived := archive.Sessions["from"]; archived {
					t.Fatalf("the session is still archived after a message was delivered to it")
				}
				if got := unarchiveHistory(t, r, "from"); len(got) != 1 || got[0] != "unarchived: a message was delivered to it" {
					t.Fatalf("unarchive history: %v", got)
				}
				if stream := archivedInStream(t, r, after, "from"); len(stream) == 0 || stream[len(stream)-1] {
					t.Fatalf("the catalog stream does not show the unarchive: %v", stream)
				}
			})
		}
	}
}

func assertStillArchived(t *testing.T, r *registry.Registry, sessionID string) {
	t.Helper()
	archive, err := r.ArchiveState()
	if err != nil {
		t.Fatal(err)
	}
	if _, archived := archive.Sessions[sessionID]; !archived {
		t.Fatalf("the session was unarchived: %v", unarchiveHistory(t, r, sessionID))
	}
	if got := unarchiveHistory(t, r, sessionID); len(got) != 0 {
		t.Fatalf("unarchive history: %v", got)
	}
}

func TestASendBegunBeforeAnArchiveDoesNotUndoItWhenItLandsAfter(t *testing.T) {
	d, r, fake, _ := projectsFixture(t)
	fake.accepted = true
	gated := &heldSendSurface{daemonSurface: fake, entered: make(chan struct{}), release: make(chan struct{})}
	d.Surfaces = []surface.Surface{gated}
	sent := make(chan int)
	go func() {
		sent <- runDashboardAction(t, d, `{"action":"send","sessionId":"from","message":"sent before the archive","author":"person"}`).Code
	}()
	<-gated.entered
	archiveFrom(t, d)
	close(gated.release)
	if code := <-sent; code != http.StatusOK {
		t.Fatalf("send: %d", code)
	}
	settleCatalog(d)
	assertStillArchived(t, r, "from")
}
