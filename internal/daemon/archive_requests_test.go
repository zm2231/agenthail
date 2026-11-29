package daemon

import (
	"context"
	"encoding/json"
	"net/http"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
)

func TestAnOpenRequestOnAnUnavailableRowUnarchivesItsSessionAndProject(t *testing.T) {
	d, r, _, _ := projectsFixture(t)
	settleCatalog(d)
	row := storedProjection(t, r, "from")
	archiveFrom(t, d)
	if response := runDashboardAction(t, d, `{"action":"project-archive","projectId":"`+row.Project.ID+`"}`); response.Code != http.StatusOK {
		t.Fatalf("project archive: %d %s", response.Code, response.Body)
	}
	view, err := d.buildCatalogViewState()
	if err != nil {
		t.Fatal(err)
	}

	asked := time.Now().Add(time.Second)
	row.Status, row.Current = surface.StatusUnknown, false
	row.WaitingOn = &surface.Waiting{Kind: surface.WaitingDialog, ID: "form-1", Since: asked, Open: []string{"form-1"}}
	if display := sessionDisplay(row, asked); display.Kind != "unavailable" {
		t.Fatalf("the row reads as %q, want unavailable", display.Kind)
	}
	d.settleArchiveActivity([]dashboardSession{row}, view)

	archive, err := r.ArchiveState()
	if err != nil {
		t.Fatal(err)
	}
	if _, archived := archive.Sessions["from"]; archived || len(archive.Projects) != 0 {
		t.Fatalf("an open request on an unavailable row stayed hidden: %+v", archive)
	}
	if got := unarchiveHistory(t, r, "from"); len(got) != 1 || got[0] != "unarchived: it is waiting on the person" {
		t.Fatalf("unarchive history: %v", got)
	}
}

func TestARequestOpenBeforeTheArchiveLeavesItArchived(t *testing.T) {
	d, r, _, _ := projectsFixture(t)
	settleCatalog(d)
	row := storedProjection(t, r, "from")
	row.Status, row.Current = surface.StatusUnknown, false
	row.WaitingOn = &surface.Waiting{Kind: surface.WaitingDialog, ID: "form-1", Since: time.Now().Add(-time.Minute), Open: []string{"form-1"}}
	archiveFrom(t, d)
	view, err := d.buildCatalogViewState()
	if err != nil {
		t.Fatal(err)
	}
	d.settleArchiveActivity([]dashboardSession{row}, view)
	if archived, err := r.SessionArchived("from"); err != nil || !archived {
		t.Fatalf("a request already open when the person archived the session undid the archive: archived=%t err=%v", archived, err)
	}
}

func TestTheCatalogPassUnarchivesARowWithNoAdapterWhoseRequestOpenedAfterTheArchive(t *testing.T) {
	d, r, _, _ := projectsFixture(t)
	settleCatalog(d)
	archiveFrom(t, d)
	settleCatalog(d)
	prior, _, err := r.CatalogProjectionFingerprint("from")
	if err != nil {
		t.Fatal(err)
	}
	row := storedProjection(t, r, "from")
	row.Status = surface.StatusUnknown
	row.WaitingOn = &surface.Waiting{Kind: surface.WaitingInput, ID: "form-1", Since: time.Now().Add(time.Second), Open: []string{"form-1"}}
	next, err := json.Marshal(row)
	if err != nil {
		t.Fatal(err)
	}
	if err := d.catalog.updateProjection("from", prior, string(next)); err != nil {
		t.Fatal(err)
	}
	d.Surfaces = nil
	d.publishCatalogPresence()
	if archived, err := r.SessionArchived("from"); err != nil || archived {
		t.Fatalf("a request on a row no adapter runs stayed hidden: archived=%t err=%v", archived, err)
	}
}

func TestARequestThatIsReDatedOnEveryReadKeepsItsFirstTimeAndTheArchive(t *testing.T) {
	d, r, fake, _ := projectsFixture(t)
	observe := func() {
		t.Helper()
		fake.observations["from"] = &surface.TurnObservation{Status: surface.StatusBusy, WaitingOn: &surface.Waiting{Kind: surface.WaitingApproval, ID: "thread:item-1", Since: time.Now().UTC(), Answerable: true}}
		session, err := r.Session("from")
		if err != nil {
			t.Fatal(err)
		}
		if _, err := d.observeTurn(context.Background(), fake, session); err != nil {
			t.Fatal(err)
		}
	}
	observe()
	first, err := r.SessionWaiting("from")
	if err != nil || first == nil {
		t.Fatalf("recorded wait: %+v err=%v", first, err)
	}
	archiveFrom(t, d)
	time.Sleep(5 * time.Millisecond)
	observe()
	again, err := r.SessionWaiting("from")
	if err != nil || again == nil || !again.Since.Equal(first.Since) {
		t.Fatalf("the wait was re-dated after the archive: first=%+v again=%+v err=%v", first, again, err)
	}
	row := storedProjection(t, r, "from")
	row.Status, row.Current, row.WaitingOn = surface.StatusUnknown, false, again
	view, err := d.buildCatalogViewState()
	if err != nil {
		t.Fatal(err)
	}
	d.settleArchiveActivity([]dashboardSession{row}, view)
	if archived, err := r.SessionArchived("from"); err != nil || !archived {
		t.Fatalf("a request open before the archive, read again after it, undid the archive: archived=%t err=%v", archived, err)
	}
}

func TestARowWithNoAdapterThatLastReadWorkingStaysArchived(t *testing.T) {
	d, r, _, _ := projectsFixture(t)
	settleCatalog(d)
	if response := runDashboardAction(t, d, `{"action":"project-archive","projectId":"`+storedProjection(t, r, "from").Project.ID+`"}`); response.Code != http.StatusOK {
		t.Fatalf("project archive: %d %s", response.Code, response.Body)
	}
	settleCatalog(d)
	prior, _, err := r.CatalogProjectionFingerprint("from")
	if err != nil {
		t.Fatal(err)
	}
	row := storedProjection(t, r, "from")
	row.Status, row.Current = surface.StatusBusy, true
	next, err := json.Marshal(row)
	if err != nil {
		t.Fatal(err)
	}
	if err := d.catalog.updateProjection("from", prior, string(next)); err != nil {
		t.Fatal(err)
	}
	d.Surfaces = nil
	d.publishCatalogPresence()
	if archive, err := r.ArchiveState(); err != nil || len(archive.Projects) != 1 {
		t.Fatalf("a stored working row no adapter runs undid the project archive: %+v err=%v", archive, err)
	}
}
