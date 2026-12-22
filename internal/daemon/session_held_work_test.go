package daemon

import (
	"encoding/json"
	"net/http"
	"reflect"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/codextest"
	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/registry/registrytest"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/codexsurface"
	"github.com/zm2231/agenthail/internal/testkit"
)

func (h *runningDaemon) heldWorkIn(path, id string) []heldWorkRow {
	h.t.Helper()
	status, payload := h.request(http.MethodGet, path, nil)
	if status != http.StatusOK {
		h.t.Fatalf("%s status=%d body=%s", path, status, payload)
	}
	var decoded struct {
		Sessions []dashboardSession `json:"sessions"`
	}
	if err := json.Unmarshal(payload, &decoded); err != nil {
		h.t.Fatal(err)
	}
	for _, session := range decoded.Sessions {
		if session.ID == id {
			return session.HeldWork
		}
	}
	return nil
}

const heldWorkProject = "repo:github.com/acme/app"

func sessionHoldingWork(t *testing.T) (*runningDaemon, *Daemon, string, string) {
	t.Helper()
	home := codextest.Home(t)
	codextest.InstallLifecycle(t, home, func(string, map[string]any) map[string]any { return nil })
	store, err := registry.Open(registrytest.Path(t))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { store.Close() })
	var d *Daemon
	h, _ := runDaemonWith(t, store, func(daemon *Daemon) { d = daemon }, codexsurface.NewCodex(unreachableDesktop))
	status, payload := h.request(http.MethodPost, "/api/v1/actions", map[string]any{"action": "session-create", "surface": "codex", "message": "Clean the build", "cwd": t.TempDir()})
	var created struct {
		Session struct {
			ID string `json:"id"`
		} `json:"session"`
	}
	if err := json.Unmarshal(payload, &created); status != http.StatusCreated || err != nil || created.Session.ID == "" {
		t.Fatalf("create status=%d body=%s err=%v", status, payload, err)
	}
	id := created.Session.ID
	item := workAs(t, d.ledgerStore(), id, ledger.WorkRequest{Action: ledger.WorkAdd, Text: "retire the nightly cron"}).Item.ID
	workAs(t, d.ledgerStore(), id, ledger.WorkRequest{Action: ledger.WorkClaim, ItemID: item})
	workAs(t, d.ledgerStore(), id, ledger.WorkRequest{Action: ledger.WorkLog, ItemID: item, Text: "dropped the stale cache step", LogType: "decision"})
	return h, d, id, item
}

func workAs(t *testing.T, store *ledger.Store, session string, req ledger.WorkRequest) ledger.WorkResult {
	t.Helper()
	req.ProjectKey, req.SessionID = heldWorkProject, session
	result, err := store.Work(req, time.Now())
	if err != nil {
		t.Fatal(err)
	}
	return result
}

func TestASessionsRowShowsAndIsFoundByTheWorkItHolds(t *testing.T) {
	h, d, id, item := sessionHoldingWork(t)
	for _, path := range []string{"/api/v1/snapshot", "/api/v1/snapshot?scope=all", "/api/v1/snapshot?scope=all&q=nightly+cron"} {
		testkit.Eventually(t, "the row on "+path+" to show the held item", 10*time.Second, func() bool {
			held := h.heldWorkIn(path, id)
			return len(held) == 1 && held[0].ItemID == item && held[0].State == "in_progress" && held[0].ProjectKey == heldWorkProject &&
				held[0].Log != nil && held[0].Log.Type == "decision" && held[0].Log.Text == "dropped the stale cache step"
		})
	}
	workAs(t, d.ledgerStore(), id, ledger.WorkRequest{Action: ledger.WorkClose, ItemID: item, Reason: "obsolete"})
	for _, path := range []string{"/api/v1/snapshot", "/api/v1/snapshot?scope=all", "/api/v1/snapshot?scope=all&q=nightly+cron"} {
		testkit.Eventually(t, "the row on "+path+" to drop the closed item", 10*time.Second, func() bool {
			return len(h.heldWorkIn(path, id)) == 0
		})
	}
}

// The daemon's store announces a write only after it commits; a store that never announces holds that gap open.
func TestAViewBuiltAfterAWorkItemClosesDropsItBeforeTheCloseIsAnnounced(t *testing.T) {
	h, d, id, item := sessionHoldingWork(t)
	const path = "/api/v1/snapshot?scope=all"
	testkit.Eventually(t, "the row to show the held item", 10*time.Second, func() bool {
		return len(h.heldWorkIn(path, id)) == 1
	})
	silent := ledger.NewStore(d.Registry.WriteDB(), d.Registry.ReadDB())
	workAs(t, silent, id, ledger.WorkRequest{Action: ledger.WorkClose, ItemID: item, Reason: "obsolete"})
	if held := h.heldWorkIn(path, id); len(held) != 0 {
		t.Fatalf("the row still shows %+v after the close committed", held)
	}
}

func openHeldWorkRegistry(t *testing.T) *registry.Registry {
	t.Helper()
	reg, err := registry.Open(registrytest.Path(t))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { reg.Close() })
	return reg
}

func TestKeptHeldWorkMatchesTheLedgerAfterEveryKindOfWrite(t *testing.T) {
	reg := openHeldWorkRegistry(t)
	d := newTestDaemon(t, reg, nil)
	recordPresentation(t, reg, surface.Session{ID: "worker", Name: "worker", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusBusy}, dashboardSession{})
	store, otherProcess := d.ledgerStore(), ledger.NewStore(reg.WriteDB(), reg.ReadDB())
	step := func(name string, holds bool, write func()) {
		t.Helper()
		if _, _, err := d.heldWorkBySession(); err != nil {
			t.Fatal(err)
		}
		write()
		kept, _, err := d.heldWorkBySession()
		if err != nil {
			t.Fatal(err)
		}
		fresh, err := readHeldWork(ledger.NewStore(reg.WriteDB(), reg.ReadDB()))
		if err != nil {
			t.Fatal(err)
		}
		if !reflect.DeepEqual(kept, fresh) {
			t.Fatalf("after %s the kept held work is\n%+v\nand the ledger holds\n%+v", name, kept, fresh)
		}
		if held := len(kept["worker"]) > 0; held != holds {
			t.Fatalf("after %s the worker holds work: %v, want %v", name, held, holds)
		}
		if listed := viewSession(t, d, "worker").HeldWork; !reflect.DeepEqual(listed, kept["worker"]) {
			t.Fatalf("after %s the list shows %+v held, want %+v", name, listed, kept["worker"])
		}
	}
	var item string
	work := func(session string, req ledger.WorkRequest) func() {
		return func() {
			if req.Action != ledger.WorkAdd {
				req.ItemID = item
			}
			if result := workAs(t, store, session, req); item == "" {
				item = result.Item.ID
			}
		}
	}
	step("adding an item", false, work("lead", ledger.WorkRequest{Action: ledger.WorkAdd, Text: "retire the nightly cron"}))
	step("claiming it", true, work("worker", ledger.WorkRequest{Action: ledger.WorkClaim}))
	step("a log", true, work("worker", ledger.WorkRequest{Action: ledger.WorkLog, Text: "dropped the stale step", LogType: "decision"}))
	step("a comment", true, work("lead", ledger.WorkRequest{Action: ledger.WorkComment, Text: "keep the weekly one"}))
	text := "retire the nightly and hourly crons"
	step("new words", true, work("worker", ledger.WorkRequest{Action: ledger.WorkEdit, Change: ledger.WorkChange{Text: &text}}))
	step("blocking it", true, work("worker", ledger.WorkRequest{Action: ledger.WorkBlock, Reason: "needs a decision"}))
	step("unblocking it", false, work("worker", ledger.WorkRequest{Action: ledger.WorkUnblock}))
	step("claiming it again", true, work("worker", ledger.WorkRequest{Action: ledger.WorkClaim}))
	step("a log from another process", true, func() {
		workAs(t, otherProcess, "worker", ledger.WorkRequest{Action: ledger.WorkLog, ItemID: item, Text: "logged by the command line", LogType: "progress"})
	})
	step("a release from another process", false, func() {
		workAs(t, otherProcess, "worker", ledger.WorkRequest{Action: ledger.WorkRelease, ItemID: item})
	})
	step("a claim from another process", true, func() {
		workAs(t, otherProcess, "worker", ledger.WorkRequest{Action: ledger.WorkClaim, ItemID: item})
	})
	step("submitting it", true, work("worker", ledger.WorkRequest{Action: ledger.WorkSubmit}))

	said := ledger.Utterance{ProjectKey: heldWorkProject, Ref: ledger.PromptRef("approve"), SpeakerID: "person", TargetID: "lead", Surface: "terminal", Text: "looks good", CapturedBy: ledger.CapturedByHook}
	if err := store.Enable(heldWorkProject, ledger.AttachEachPrompt); err != nil {
		t.Fatal(err)
	}
	if _, _, err := store.RecordUtterance(said); err != nil {
		t.Fatal(err)
	}
	step("the person's approval", false, work("lead", ledger.WorkRequest{Action: ledger.WorkApprove, UtteranceID: said.Ref}))
	step("finding that approval was not the person's words", true, func() {
		if done, err := store.ReclassifyUtterance(heldWorkProject, said.Ref, "scheduled", time.Now()); err != nil || !done {
			t.Fatalf("reclassify: %v %v", done, err)
		}
	})

	moved := "repo:github.com/acme/renamed"
	step("moving the project, before the daemon hears of it", true, func() {
		if _, err := reg.AdoptProjectMoves([]registry.ProjectMove{{From: heldWorkProject, To: moved, ChangedAt: time.Now(), OriginHost: "h-a"}}); err != nil {
			t.Fatal(err)
		}
	})
	if kept, _, err := d.heldWorkBySession(); err != nil || kept["worker"][0].ProjectKey != moved {
		t.Fatalf("held work after the move: %+v, %v", kept, err)
	}
}

func TestKeptHeldWorkFollowsTheOrderItsOwnerGivesTheLedger(t *testing.T) {
	reg, ownerReg := openHeldWorkRegistry(t), openHeldWorkRegistry(t)
	d := newTestDaemon(t, reg, nil)
	replica, owner := d.ledgerStore(), ledger.NewCachedStore(ownerReg.WriteDB(), ownerReg.ReadDB())
	replicaID, ownerID := registryHostID(t, reg), registryHostID(t, ownerReg)
	item := workAs(t, owner, "lead", ledger.WorkRequest{Action: ledger.WorkAdd, Text: "retire the nightly cron"}).Item.ID
	workAs(t, owner, "worker", ledger.WorkRequest{Action: ledger.WorkClaim, ItemID: item})
	if err := owner.ClaimOwnership(heldWorkProject, replicaID, false); err != nil {
		t.Fatal(err)
	}
	if err := replica.AssignOwner(heldWorkProject, ownerID); err != nil {
		t.Fatal(err)
	}
	latest := func() string {
		t.Helper()
		kept, _, err := d.heldWorkBySession()
		if err != nil {
			t.Fatal(err)
		}
		fresh, err := readHeldWork(ledger.NewStore(reg.WriteDB(), reg.ReadDB()))
		if err != nil {
			t.Fatal(err)
		}
		if !reflect.DeepEqual(kept, fresh) {
			t.Fatalf("the kept held work is\n%+v\nand the ledger holds\n%+v", kept, fresh)
		}
		if len(kept["worker"]) != 1 {
			t.Fatalf("held work: %+v", kept)
		}
		if log := kept["worker"][0].Log; log != nil {
			return log.Text
		}
		return ""
	}
	pull := func() {
		t.Helper()
		_, cursor, err := replica.Owner(heldWorkProject)
		if err != nil {
			t.Fatal(err)
		}
		events, err := owner.ExportEvents(heldWorkProject, cursor, 100)
		if err != nil {
			t.Fatal(err)
		}
		if err := replica.ApplyPulled(heldWorkProject, ownerID, events); err != nil {
			t.Fatal(err)
		}
	}
	pull()
	latest()
	workAs(t, replica, "worker", ledger.WorkRequest{Action: ledger.WorkLog, ItemID: item, Text: "written on the replica", LogType: "progress"})
	if got := latest(); got != "written on the replica" {
		t.Fatalf("latest log %q", got)
	}
	workAs(t, owner, "worker", ledger.WorkRequest{Action: ledger.WorkLog, ItemID: item, Text: "written on the owner", LogType: "progress"})
	pending, err := replica.PendingReplay(heldWorkProject, 100)
	if err != nil || len(pending) != 1 {
		t.Fatalf("pending %d, %v", len(pending), err)
	}
	seqs, err := owner.AcceptEvents(heldWorkProject, replicaID, pending)
	if err != nil {
		t.Fatal(err)
	}
	pull()
	if got := latest(); got != "written on the replica" {
		t.Fatalf("latest log once the owner ordered its own first: %q", got)
	}
	if err := replica.MarkReplayed(heldWorkProject, pending, seqs); err != nil {
		t.Fatal(err)
	}
	latest()
}

func registryHostID(t *testing.T, reg *registry.Registry) string {
	t.Helper()
	var id string
	if err := reg.ReadDB().QueryRow(`SELECT host_id FROM host_identity WHERE id=1`).Scan(&id); err != nil {
		t.Fatal(err)
	}
	return id
}
