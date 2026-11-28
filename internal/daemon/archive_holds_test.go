package daemon

import (
	"context"
	"errors"
	"net/http"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

// closedSurface reports its sessions the way a Claude host does once it has
// closed them: a row can still read busy, but nothing runs it.
type closedSurface struct{ *daemonSurface }

func (closedSurface) Presence(_ surface.Session, input surface.PresenceInput) (bool, string) {
	if input.QueueCount > 0 {
		return true, "queued"
	}
	return false, ""
}

func archiveFrom(t *testing.T, d *Daemon) {
	t.Helper()
	if response := runDashboardAction(t, d, `{"action":"session-archive","sessionId":"from"}`); response.Code != http.StatusOK {
		t.Fatalf("archive: %d %s", response.Code, response.Body)
	}
}

func settleCatalog(d *Daemon) {
	d.discoverCatalog(context.Background())
	d.publishCatalogPresence()
}

func unarchiveHistory(t *testing.T, r *registry.Registry, sessionID string) []string {
	t.Helper()
	entries, err := r.ListHistory(100, sessionID)
	if err != nil {
		t.Fatal(err)
	}
	var results []string
	for _, entry := range entries {
		if entry.Kind == "session-operation" && strings.HasPrefix(entry.Result, "unarchived") {
			results = append(results, entry.Result)
		}
	}
	return results
}

func TestAnArchiveCancelsWhatWaitsForTheSessionAndItStaysArchivedForTakeover(t *testing.T) {
	d, r, _, _ := projectsFixture(t)
	if _, err := r.QueueMessageWithOptions("from", "[intent ledger] W48 is in review without a brief", "review-brief:W48", surface.SendOptions{SourceSessionID: surface.SystemSessionID}); err != nil {
		t.Fatal(err)
	}
	if _, err := r.QueueCompact("from"); err != nil {
		t.Fatal(err)
	}
	_, intentID, err := r.QueueDeliveryWithIntent("from", "please rebase", "", surface.SendOptions{SourceSessionID: "to"})
	if err != nil {
		t.Fatal(err)
	}

	archiveFrom(t, d)
	settleCatalog(d)

	if row := storedProjection(t, r, "from"); !row.Archived || row.QueueCount != 0 {
		t.Fatalf("work queued before the archive revived it: %+v", row)
	}
	if got := unarchiveHistory(t, r, "from"); len(got) != 0 {
		t.Fatalf("unarchived: %v", got)
	}
	if verdict := d.holderVerdict(context.Background(), "from"); verdict != ledger.HolderArchived {
		t.Fatalf("takeover judges the archived holder %q", verdict)
	}
	intent, err := r.DeliveryIntent(intentID)
	if err != nil {
		t.Fatal(err)
	}
	if intent.Status != registry.DeliveryIntentFailed || intent.Failure != registry.ArchivedUndelivered {
		t.Fatalf("the sender reads its message as %s %q", intent.Status, intent.Failure)
	}
	asks, err := r.OpenAsks()
	if err != nil {
		t.Fatal(err)
	}
	told := false
	for _, ask := range asks {
		told = told || ask.Origin == registry.AskOriginDelivery && ask.SessionID == "to"
		if ask.SessionID == "from" {
			t.Fatalf("an ask stands on the archived session: %+v", ask)
		}
	}
	if !told {
		t.Fatalf("the sender was not told its message was not delivered: %+v", asks)
	}
}

func TestNothingAgenthailQueuesRevivesAnArchivedSessionButAnAgentsNewMessageDoes(t *testing.T) {
	d, r, _, _ := projectsFixture(t)
	archiveFrom(t, d)

	if _, err := r.QueueMessageWithOptions("from", "[intent ledger] a notice", "notice-1", surface.SendOptions{SourceSessionID: surface.SystemSessionID}); !errors.Is(err, registry.ErrSessionArchived) {
		t.Fatalf("a daemon notice to an archived session: %v", err)
	}
	if sent, err := d.sendNotice(noticeRecipient{sessionID: "from", role: "holder"}, "[intent ledger] another notice", "notice-2"); sent || err != nil {
		t.Fatalf("sendNotice to an archived session: sent=%t err=%v", sent, err)
	}
	if _, err := d.dispatcher().DeliverWithOptions(context.Background(), d.Surfaces[0], &surface.Session{ID: "from", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop}, "[agenthail] notice", "", surface.SendOptions{SourceSessionID: surface.SystemSessionID}); !errors.Is(err, registry.ErrSessionArchived) {
		t.Fatalf("a daemon delivery to an archived session: %v", err)
	}
	outcome, err := r.QueueIdleCompaction("from", time.Now())
	if err != nil || outcome != registry.IdleCompactionArchived {
		t.Fatalf("idle compaction of an archived session: %s %v", outcome, err)
	}
	settleCatalog(d)
	if row := storedProjection(t, r, "from"); !row.Archived {
		t.Fatalf("daemon work revived the archived session: %+v", row)
	}

	if _, _, err := r.QueueDeliveryWithIntent("from", "one more thing", "", surface.SendOptions{SourceSessionID: "to"}); err != nil {
		t.Fatal(err)
	}
	settleCatalog(d)
	if row := storedProjection(t, r, "from"); row.Archived {
		t.Fatalf("an agent's new message left the session archived: %+v", row)
	}
	if got := unarchiveHistory(t, r, "from"); len(got) != 1 || got[0] != "unarchived: work was queued for it" {
		t.Fatalf("unarchive history: %v", got)
	}
}

func TestABusyRowWithNothingRunningItStaysArchivedAndARunningOneDoesNot(t *testing.T) {
	d, r, fake, _ := projectsFixture(t)
	d.Surfaces = []surface.Surface{closedSurface{fake}}
	from := fake.sessions["from"]
	from.Status = surface.StatusBusy
	fake.sessions["from"] = from
	if err := r.RecordObservedSession(from); err != nil {
		t.Fatal(err)
	}
	archiveFrom(t, d)
	settleCatalog(d)
	if row := storedProjection(t, r, "from"); !row.Archived {
		t.Fatalf("a busy row its archive closed was unarchived: %+v", row)
	}

	d.Surfaces = []surface.Surface{fake}
	settleCatalog(d)
	if row := storedProjection(t, r, "from"); row.Archived {
		t.Fatalf("a session still working stayed archived: %+v", row)
	}
	if got := unarchiveHistory(t, r, "from"); len(got) != 1 || got[0] != "unarchived: it is working" {
		t.Fatalf("unarchive history: %v", got)
	}
	if verdict := d.holderVerdict(context.Background(), "from"); verdict != ledger.HolderLive {
		t.Fatalf("takeover judges a working holder %q", verdict)
	}
}
