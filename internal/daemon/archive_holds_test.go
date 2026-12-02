package daemon

import (
	"context"
	"errors"
	"net/http"
	"strings"
	"sync"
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

// stoppingSurface ends a session's run when asked, so the surface lists it
// idle from then on while the catalog still holds the row it read busy.
type stoppingSurface struct{ *daemonSurface }

func (s stoppingSurface) StopRun(_ context.Context, session *surface.Session) (surface.RunStop, error) {
	stopped := s.sessions[session.ID]
	stopped.Status = surface.StatusIdle
	s.sessions[session.ID] = stopped
	return surface.RunStop{Stopped: true}, nil
}

func TestARowReadBusyBeforeTheArchiveStoppedItsRunLeavesItArchivedUntilItIsReadWorkingAgain(t *testing.T) {
	d, r, fake, _ := projectsFixture(t)
	running := fake.sessions["from"]
	running.Status = surface.StatusBusy
	fake.sessions["from"] = running
	settleCatalog(d)
	if row := storedProjection(t, r, "from"); row.Status != surface.StatusBusy || !row.Current {
		t.Fatalf("row before the archive: %+v", row)
	}
	d.Surfaces = []surface.Surface{stoppingSurface{fake}}
	archiveFrom(t, d)
	settleCatalog(d)
	if row := storedProjection(t, r, "from"); !row.Archived || row.Status != surface.StatusIdle {
		t.Fatalf("a session whose run the archive stopped came back: %+v history %v", row, unarchiveHistory(t, r, "from"))
	}

	fake.sessions["from"] = running
	settleCatalog(d)
	if row := storedProjection(t, r, "from"); row.Archived {
		t.Fatalf("a session read working after the archive stayed archived: %+v", row)
	}
	if got := unarchiveHistory(t, r, "from"); len(got) != 1 || got[0] != "unarchived: it is working" {
		t.Fatalf("unarchive history: %v", got)
	}
}

func TestABusyRowReadInTheArchivesOwnMillisecondLeavesItArchived(t *testing.T) {
	d, r, fake, _ := projectsFixture(t)
	running := fake.sessions["from"]
	running.Status = surface.StatusBusy
	fake.sessions["from"] = running
	settleCatalog(d)
	archiveFrom(t, d)
	view, err := d.buildCatalogViewState()
	if err != nil {
		t.Fatal(err)
	}
	archivedAt := view.archive.Sessions["from"]
	row := storedProjection(t, r, "from")
	row.Status, row.Current, row.StatusReadAt = surface.StatusBusy, true, archivedAt.Add(999*time.Microsecond)
	d.settleArchiveActivity([]dashboardSession{row}, view)
	if archive, err := r.ArchiveState(); err != nil || archive.Sessions["from"].IsZero() {
		t.Fatalf("a busy row read in the archive's millisecond unarchived it: %+v %v", archive, err)
	}
	row.StatusReadAt = archivedAt.Add(time.Millisecond)
	d.settleArchiveActivity([]dashboardSession{row}, view)
	if got := unarchiveHistory(t, r, "from"); len(got) != 1 || got[0] != "unarchived: it is working" {
		t.Fatalf("a busy row read a millisecond after the archive: unarchive history %v", got)
	}
}

func TestAQueueCountReadBeforeTheArchiveUnarchivesNeitherTheSessionNorItsProject(t *testing.T) {
	d, r, _, _ := projectsFixture(t)
	if _, err := r.QueueMessageWithOptions("from", "follow up", "", surface.SendOptions{}); err != nil {
		t.Fatal(err)
	}
	settleCatalog(d)
	stale := storedProjection(t, r, "from")
	if stale.QueueCount != 1 {
		t.Fatalf("queue count before the archive: %d", stale.QueueCount)
	}
	archiveFrom(t, d)
	if response := runDashboardAction(t, d, `{"action":"project-archive","projectId":"`+stale.Project.ID+`"}`); response.Code != http.StatusOK {
		t.Fatalf("project archive: %d %s", response.Code, response.Body)
	}
	view, err := d.buildCatalogViewState()
	if err != nil {
		t.Fatal(err)
	}
	d.settleArchiveActivity([]dashboardSession{stale}, view)
	archive, err := r.ArchiveState()
	if err != nil {
		t.Fatal(err)
	}
	if _, ok := archive.Sessions["from"]; !ok || len(archive.Projects) != 1 {
		t.Fatalf("a queue count read before the archive unarchived: %+v", archive)
	}
}

func TestAMessageClaimedBeforeTheArchiveIsNotSentAfterIt(t *testing.T) {
	for _, source := range []string{surface.SystemSessionID, "to"} {
		t.Run(source, func(t *testing.T) {
			d, r, fake, _ := projectsFixture(t)
			queueID, intentID, err := r.QueueDeliveryWithIntent("from", "please rebase", "", surface.SendOptions{SourceSessionID: source})
			if err != nil {
				t.Fatal(err)
			}
			claimed, err := r.ClaimNextMessage("from", time.Now())
			if err != nil || claimed == nil || claimed.ID != queueID {
				t.Fatalf("claim: %+v %v", claimed, err)
			}
			archiveFrom(t, d)
			settleCatalog(d)
			if row := storedProjection(t, r, "from"); !row.Archived {
				t.Fatalf("a message claimed before the archive unarchived the session: %+v", row)
			}

			session := fake.sessions["from"]
			d.drainClaimedMessage(context.Background(), fake, &session, func(time.Time) (*registry.QueuedMessage, error) { return claimed, nil })
			if sent := fake.sentMessages(); len(sent) != 0 {
				t.Fatalf("the message reached the archived session: %v", sent)
			}
			item, err := r.QueueItem(queueID, d.adapters())
			if err != nil || item.Status != "canceled" {
				t.Fatalf("queue item: %+v %v", item, err)
			}
			intent, err := r.DeliveryIntent(intentID)
			if err != nil || intent.Status != registry.DeliveryIntentFailed || intent.Failure != registry.ArchivedUndelivered {
				t.Fatalf("intent: %+v %v", intent, err)
			}
			settleCatalog(d)
			if row := storedProjection(t, r, "from"); !row.Archived {
				t.Fatalf("the session was unarchived: %+v", row)
			}
		})
	}
}

type heldSendSurface struct {
	*daemonSurface
	entered chan struct{}
	release chan struct{}
	mu      sync.Mutex
	order   []string
}

func (g *heldSendSurface) note(step string) {
	g.mu.Lock()
	defer g.mu.Unlock()
	g.order = append(g.order, step)
}

func (g *heldSendSurface) SendWithOptions(ctx context.Context, session *surface.Session, message string, options surface.SendOptions) (*surface.SendResult, error) {
	close(g.entered)
	<-g.release
	defer g.note("send")
	return g.daemonSurface.SendWithOptions(ctx, session, message, options)
}

func (g *heldSendSurface) Send(ctx context.Context, session *surface.Session, message string) (*surface.SendResult, error) {
	return g.SendWithOptions(ctx, session, message, surface.SendOptions{})
}

func (g *heldSendSurface) StopRun(context.Context, *surface.Session) (surface.RunStop, error) {
	g.note("stop")
	return surface.RunStop{Stopped: true}, nil
}

func TestAnArchiveWaitsForAnAgenthailNoticeAlreadyOnItsWayAndThenStopsWhatItStarted(t *testing.T) {
	d, r, fake, _ := projectsFixture(t)
	gated := &heldSendSurface{daemonSurface: fake, entered: make(chan struct{}), release: make(chan struct{})}
	d.Surfaces = []surface.Surface{gated}
	if _, err := r.QueueMessageWithOptions("from", "[intent ledger] W48 is in review without a brief", "review-brief:W48", surface.SendOptions{SourceSessionID: surface.SystemSessionID}); err != nil {
		t.Fatal(err)
	}
	claimed, err := r.ClaimNextMessage("from", time.Now())
	if err != nil || claimed == nil {
		t.Fatalf("claim: %+v %v", claimed, err)
	}
	session := fake.sessions["from"]
	sent := make(chan struct{})
	go func() {
		defer close(sent)
		d.drainClaimedMessage(context.Background(), gated, &session, func(time.Time) (*registry.QueuedMessage, error) { return claimed, nil })
	}()
	<-gated.entered

	archived := make(chan int)
	go func() {
		archived <- runDashboardAction(t, d, `{"action":"session-archive","sessionId":"from"}`).Code
	}()
	select {
	case code := <-archived:
		t.Fatalf("the archive finished (%d) while a notice was on its way to the session", code)
	case <-time.After(200 * time.Millisecond):
	}
	close(gated.release)
	if code := <-archived; code != http.StatusOK {
		t.Fatalf("archive: %d", code)
	}
	<-sent
	gated.mu.Lock()
	order := strings.Join(gated.order, ",")
	gated.mu.Unlock()
	if order != "send,stop" {
		t.Fatalf("the archive did not stop the run the notice started: %s", order)
	}
	settleCatalog(d)
	if row := storedProjection(t, r, "from"); !row.Archived {
		t.Fatalf("the session was unarchived: %+v", row)
	}
}

func TestALedgerCheckerArchivedAtItsEndWaitsForANoticeAlreadyOnItsWay(t *testing.T) {
	d, r, fake, _ := projectsFixture(t)
	held := &heldSendSurface{daemonSurface: fake, entered: make(chan struct{}), release: make(chan struct{})}
	d.Surfaces = []surface.Surface{held}
	if _, err := r.QueueMessageWithOptions("from", "[agenthail] background tasks stopped", "host-retired:1", surface.SendOptions{SourceSessionID: surface.SystemSessionID}); err != nil {
		t.Fatal(err)
	}
	claimed, err := r.ClaimNextMessage("from", time.Now())
	if err != nil || claimed == nil {
		t.Fatalf("claim: %+v %v", claimed, err)
	}
	session := fake.sessions["from"]
	go d.drainClaimedMessage(context.Background(), held, &session, func(time.Time) (*registry.QueuedMessage, error) { return claimed, nil })
	<-held.entered

	ended := make(chan struct{})
	go func() {
		defer close(ended)
		d.endChecker(context.Background(), "from")
	}()
	select {
	case <-ended:
		t.Fatal("the checker was archived while a notice was on its way to it")
	case <-time.After(200 * time.Millisecond):
	}
	close(held.release)
	<-ended
	if archived, err := r.SessionArchived("from"); err != nil || !archived {
		t.Fatalf("archived=%t err=%v", archived, err)
	}
}
