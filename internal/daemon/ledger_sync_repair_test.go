package daemon

import (
	"context"
	"net/http"
	"os"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/testkit"
)

type sharedLedger struct {
	mac, owner *federationNode
	host       *pairedHost
}

// shareLedger pairs two hosts that sync only when a test asks, with a ledger both hold.
func shareLedger(t *testing.T) sharedLedger {
	t.Helper()
	mac, owner, record := widgetOnTwoHostsWith(t, func(f *federation) { f.ledgerSyncEvery = time.Hour })
	if err := ledger.NewStore(mac.reg.WriteDB(), mac.reg.ReadDB()).Enable(widgetKey, ledger.AttachEachPrompt); err != nil {
		t.Fatal(err)
	}
	mustLedger(t, mac, "/api/v1/ledger/owner", ledgerOwnerRequest{ProjectKey: widgetKey, Host: "vps"}, nil)
	host, found := mac.daemon.pairedHost(record.ID)
	if !found {
		t.Fatal("the owner is not paired")
	}
	s := sharedLedger{mac: mac, owner: owner, host: host}
	for _, text := range []string{"index the files", "rank the results", "show the source"} {
		s.add(t, mac, "local-a", text)
	}
	capturePrompt(t, mac, "local-a", "p-before", "words from before the backup")
	s.sync(t)
	sameLedgerOnBothHosts(t, widgetKey, mac, owner)
	return s
}

func (s sharedLedger) add(t *testing.T, node *federationNode, session, text string) string {
	t.Helper()
	var added ledger.WorkResult
	mustLedger(t, node, "/api/v1/ledger/work", ledger.WorkRequest{ProjectKey: widgetKey, SessionID: session, Action: ledger.WorkAdd, Text: text}, &added)
	return added.Item.ID
}

func (s sharedLedger) sync(t *testing.T) {
	t.Helper()
	s.mac.daemon.syncLedgerHost(context.Background(), s.host)
}

func (s sharedLedger) head(t *testing.T) int64 {
	t.Helper()
	head, err := s.owner.daemon.ledgerStore().LatestSeq(widgetKey)
	if err != nil {
		t.Fatal(err)
	}
	return head
}

// whileNotSyncing keeps the background sync, which any write on the paired host wakes, from seeing fn half done.
func (s sharedLedger) whileNotSyncing(fn func()) {
	s.host.ledgerMu.Lock()
	defer s.host.ledgerMu.Unlock()
	fn()
}

// restoreOwner leaves the owner as a backup taken when its log ended at head: its newer events are gone and their
// positions are given out again. The paired host sees nothing of it before then has run.
func (s sharedLedger) restoreOwner(t *testing.T, head int64, then ...func()) {
	t.Helper()
	s.whileNotSyncing(func() {
		s.rewindOwner(t, head)
		for _, fn := range then {
			fn()
		}
	})
}

func (s sharedLedger) rewindOwner(t *testing.T, head int64) {
	t.Helper()
	// Event times have whole seconds, and what follows a restore is later than what it lost.
	time.Sleep(1100 * time.Millisecond)
	for _, query := range []string{`DELETE FROM ledger_events WHERE seq>?1`, `UPDATE sqlite_sequence SET seq=?1 WHERE name='ledger_events'`} {
		if _, err := s.owner.reg.WriteDB().Exec(query, head); err != nil {
			t.Fatal(err)
		}
	}
	s.owner.daemon.ledgerStore().Forget(widgetKey)
}

// forgetState leaves the paired host's daemon knowing of the sync only what a restart leaves it: its registry and files.
func (s sharedLedger) forgetState(t *testing.T) {
	t.Helper()
	s.host.ledgerMu.Lock()
	s.host.ledgerPulled = nil
	s.host.ledgerMu.Unlock()
	health, told := &s.mac.daemon.ledgerSync, &s.mac.daemon.ledgerTold
	health.mu.Lock()
	health.byProject = nil
	health.mu.Unlock()
	told.mu.Lock()
	told.keys, told.files, told.failed = nil, nil, nil
	told.mu.Unlock()
}

func (s sharedLedger) leadTold(t *testing.T) []string {
	t.Helper()
	rows, err := s.mac.reg.ReadDB().Query(`SELECT message FROM message_queue WHERE session_id='lead' AND delivery_key LIKE 'ledger-%' ORDER BY id`)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	var told []string
	for rows.Next() {
		var message string
		if err := rows.Scan(&message); err != nil {
			t.Fatal(err)
		}
		told = append(told, message)
	}
	return told
}

func (s sharedLedger) itemTitle(t *testing.T, node *federationNode, id string) string {
	t.Helper()
	board, err := ledger.NewStore(node.reg.WriteDB(), node.reg.ReadDB()).Board(widgetKey)
	if err != nil {
		t.Fatal(err)
	}
	for _, item := range board.WorkItems() {
		if item.ID == id {
			return item.Text
		}
	}
	return ""
}

func ledgerFiles(t *testing.T, node *federationNode) []string {
	t.Helper()
	entries, err := os.ReadDir(ledger.SetAsideDir(node.reg.Path()))
	if err != nil && !os.IsNotExist(err) {
		t.Fatal(err)
	}
	var names []string
	for _, entry := range entries {
		names = append(names, entry.Name())
	}
	return names
}

func TestAPairedHostFollowsAnOwnerRestoredFromABackup(t *testing.T) {
	s := shareLedger(t)
	backup := s.head(t)
	lost := s.add(t, s.mac, "local-a", "made after the backup")
	gone := s.add(t, s.mac, "local-a", "also made after the backup")
	words := capturePrompt(t, s.mac, "local-a", "p-after", "words from after the backup")
	mustLedger(t, s.mac, "/api/v1/ledger/work", ledger.WorkRequest{ProjectKey: widgetKey, SessionID: "local-a", Action: ledger.WorkComment, ItemID: lost, Text: "a comment on the lost item"}, nil)
	s.sync(t)
	sameLedgerOnBothHosts(t, widgetKey, s.mac, s.owner)

	s.restoreOwner(t, backup, func() {
		if id := s.add(t, s.owner, "remote-a", "made after the restore"); id != lost {
			t.Fatalf("the owner gave the new item %s, want the lost item's id %s", id, lost)
		}
	})
	s.sync(t)
	sameLedgerOnBothHosts(t, widgetKey, s.mac, s.owner)
	if title := s.itemTitle(t, s.mac, lost); title != "made after the restore" {
		t.Fatalf("%s reads %q on the paired host", lost, title)
	}
	if n := countEvents(t, s.owner.reg, ledger.EventUtterance, words); n != 1 {
		t.Fatalf("the words captured after the backup are on the owner %d times", n)
	}

	view := syncViewOf(t, s.mac)
	if view.Log != "match" || len(view.SetAside) != 1 || view.SetAside[0].Events != 3 {
		t.Fatalf("sync status after the repair: %+v", view)
	}
	file, err := os.ReadFile(view.SetAside[0].File)
	if err != nil || !strings.Contains(string(file), "a comment on the lost item") || !strings.Contains(string(file), "also made after the backup") {
		t.Fatalf("the file holds %s (%v)", file, err)
	}
	s.sync(t)
	told := s.leadTold(t)
	if len(told) != 1 || !strings.Contains(told[0], lost+` was "made after the backup", and is now "made after the restore"`) || !strings.Contains(told[0], gone+` was "also made after the backup", and is free`) || !strings.Contains(told[0], view.SetAside[0].File) {
		t.Fatalf("the lead was told %q", told)
	}

	s.forgetState(t)
	if view := syncViewOf(t, s.mac); len(view.SetAside) != 1 {
		t.Fatalf("a restart forgot what was set aside: %+v", view)
	}
	if err := os.Remove(view.SetAside[0].File); err != nil {
		t.Fatal(err)
	}
	if view := syncViewOf(t, s.mac); len(view.SetAside) != 0 {
		t.Fatalf("a deleted file is still reported: %+v", view)
	}
}

func TestAnUnsentCommentOnALostItemDoesNotLandOnTheItemThatTookItsID(t *testing.T) {
	s := shareLedger(t)
	backup := s.head(t)
	lost := s.add(t, s.mac, "local-a", "made after the backup")
	s.owner.gate.proxyDown.Store(true)
	payload := `{"itemId":"` + lost + `","sessionId":"local-a","text":"written offline"}`
	if _, err := s.mac.daemon.ledgerStore().AppendEvent(ledger.Event{ProjectKey: widgetKey, Type: ledger.EventWorkComment, Payload: []byte(payload), ActorSessionID: "local-a"}); err != nil {
		t.Fatal(err)
	}
	s.restoreOwner(t, backup, func() { s.add(t, s.owner, "remote-a", "made after the restore") })
	s.owner.gate.proxyDown.Store(false)
	testkit.Eventually(t, "the paired host to follow the restored owner", 20*time.Second, func() bool {
		s.sync(t)
		return s.itemTitle(t, s.mac, lost) == "made after the restore"
	})
	sameLedgerOnBothHosts(t, widgetKey, s.mac, s.owner)
	if n := countEvents(t, s.owner.reg, ledger.EventWorkComment, "written offline"); n != 0 {
		t.Fatal("the comment on the lost item landed on the item that took its id")
	}
	if view := syncViewOf(t, s.mac); len(view.SetAside) != 1 || view.SetAside[0].Events != 2 {
		t.Fatalf("sync status: %+v", view)
	}
}

func TestWordsAreStillSentWithoutAConfirmedDifference(t *testing.T) {
	cases := map[string]func(t *testing.T, s sharedLedger) (undo func()){
		"this host is behind": func(t *testing.T, s sharedLedger) func() {
			s.add(t, s.owner, "remote-a", "not pulled yet")
			return nil
		},
		"the owner cannot answer the check": func(t *testing.T, s sharedLedger) func() {
			s.add(t, s.owner, "remote-a", "not pulled yet")
			s.owner.gate.digestsRefused.Store(true)
			return nil
		},
		"the owner's pages fail": func(t *testing.T, s sharedLedger) func() {
			s.owner.gate.pullsRefused.Store(true)
			return func() { s.owner.gate.pullsRefused.Store(false) }
		},
		"no check has run since the start": func(t *testing.T, s sharedLedger) func() {
			s.forgetState(t)
			return nil
		},
		"the owner was offline": func(t *testing.T, s sharedLedger) func() {
			s.owner.gate.proxyDown.Store(true)
			s.sync(t)
			s.owner.gate.proxyDown.Store(false)
			testkit.Eventually(t, "the owner to be back", 20*time.Second, func() bool { return s.mac.daemon.hostConnected(s.host.record.ID) })
			return nil
		},
	}
	for name, arrange := range cases {
		t.Run(name, func(t *testing.T) {
			s := shareLedger(t)
			undo := arrange(t, s)
			words := capturePrompt(t, s.mac, "local-a", "p-sent", "words to send")
			testkit.Eventually(t, "the words to reach the owner", 10*time.Second, func() bool {
				s.sync(t)
				return countEvents(t, s.owner.reg, ledger.EventUtterance, words) == 1
			})
			if undo != nil {
				undo()
			}
			s.sync(t)
			sameLedgerOnBothHosts(t, widgetKey, s.mac, s.owner)
			if files := ledgerFiles(t, s.mac); len(files) != 0 {
				t.Fatalf("events were set aside: %v", files)
			}
		})
	}
}

func TestALedgerWhoseOwnerLostTooMuchStopsAndKeepsEverything(t *testing.T) {
	cases := map[string]struct {
		before func(t *testing.T, s sharedLedger)
		keep   func(t *testing.T, s sharedLedger) int64
	}{
		"an empty owner":    {keep: func(*testing.T, sharedLedger) int64 { return 0 }},
		"most events lost":  {keep: func(t *testing.T, s sharedLedger) int64 { return 2 }},
		"an old event lost": {before: ageLastEvent, keep: func(t *testing.T, s sharedLedger) int64 { return s.head(t) - 1 }},
	}
	for name, test := range cases {
		t.Run(name, func(t *testing.T) {
			s := shareLedger(t)
			if test.before != nil {
				test.before(t, s)
			}
			before, _ := eventLog(t, widgetKey, s.mac.reg, "owner_seq")
			s.restoreOwner(t, test.keep(t, s))
			s.sync(t)
			words := capturePrompt(t, s.mac, "local-a", "p-stopped", "words while stopped")
			s.sync(t)
			if after, _ := eventLog(t, widgetKey, s.mac.reg, "owner_seq"); after != before {
				t.Fatalf("the paired host's log changed\nbefore:\n%s\nafter:\n%s", before, after)
			}
			if n := countEvents(t, s.owner.reg, ledger.EventUtterance, words); n != 0 {
				t.Fatal("words were sent to an owner whose log differs")
			}
			pulls := s.owner.gate.ledgerPulls.Load()
			s.sync(t)
			if more := s.owner.gate.ledgerPulls.Load() - pulls; more != 0 {
				t.Fatalf("a stopped ledger asked the owner for events %d times", more)
			}
			view := syncViewOf(t, s.mac)
			if view.Stopped == "" || view.Log != "mismatch" || view.Lag != nil || view.Unreplayed != 1 || len(view.SetAside) != 0 {
				t.Fatalf("sync status: %+v", view)
			}
			code, body := ledgerRequest(t, s.mac, "/api/v1/ledger/work", ledger.WorkRequest{ProjectKey: widgetKey, SessionID: "local-a", Action: ledger.WorkAdd, Text: "refused"})
			if code != http.StatusConflict || !strings.Contains(body, "is stopped") {
				t.Fatalf("a write that needs the owner answered %d %s", code, body)
			}
			s.forgetState(t)
			testkit.Eventually(t, "the restarted daemon to find the stop again", 20*time.Second, func() bool { s.sync(t); return syncViewOf(t, s.mac).Stopped != "" })
			if told := s.leadTold(t); len(told) != 1 || !strings.Contains(told[0], "is stopped") || !strings.Contains(told[0], "--accept") {
				t.Fatalf("the lead was told %q", told)
			}
		})
	}
}

func TestLogsThatAgreeAgainByTheTimeTheyAreReadTellNobody(t *testing.T) {
	s := shareLedger(t)
	head := s.head(t)
	changed := `UPDATE ledger_events SET created_at='2026-01-02T03:04:05Z' WHERE project_key=? AND `
	read := func(r *http.Request) {
		if r.URL.Query().Get("after") != strconv.FormatInt(head-1, 10) {
			return
		}
		s.owner.gate.beforeLedgerRead.Store(nil)
		if _, err := s.mac.reg.WriteDB().Exec(changed+`owner_seq=?`, widgetKey, head); err != nil {
			t.Error(err)
		}
		s.mac.daemon.ledgerStore().Forget(widgetKey)
	}
	s.owner.gate.beforeLedgerRead.Store(&read)
	if _, err := s.owner.reg.WriteDB().Exec(changed+`seq=?`, widgetKey, head); err != nil {
		t.Fatal(err)
	}
	s.owner.daemon.ledgerStore().Forget(widgetKey)
	s.sync(t)
	if s.owner.gate.beforeLedgerRead.Load() != nil {
		t.Fatal("this host never read the owner's events to explain the difference")
	}
	if view := syncViewOf(t, s.mac); view.Held != "" || view.Stopped != "" {
		t.Fatalf("sync status: %+v", view)
	}
	s.sync(t)
	sameLedgerOnBothHosts(t, widgetKey, s.mac, s.owner)
	if view := syncViewOf(t, s.mac); view.Log != "match" {
		t.Fatalf("sync status: %+v", view)
	}
	if told := s.leadTold(t); len(told) != 0 {
		t.Fatalf("the lead was told %q", told)
	}
}

func TestTheLeadHearsOfAStopAfterAHoldAtTheSamePosition(t *testing.T) {
	s := shareLedger(t)
	if _, err := s.owner.reg.WriteDB().Exec(`UPDATE ledger_events SET ref='changed' WHERE project_key=? AND seq=3`, widgetKey); err != nil {
		t.Fatal(err)
	}
	s.owner.daemon.ledgerStore().Forget(widgetKey)
	s.sync(t)
	if view := syncViewOf(t, s.mac); view.Held == "" || view.FirstDiff != 3 {
		t.Fatalf("sync status: %+v", view)
	}
	s.restoreOwner(t, 2)
	s.sync(t)
	if view := syncViewOf(t, s.mac); view.Stopped == "" || view.FirstDiff != 3 {
		t.Fatalf("sync status: %+v", view)
	}
	s.forgetState(t)
	testkit.Eventually(t, "the restarted daemon to find the stop again", 20*time.Second, func() bool { s.sync(t); return syncViewOf(t, s.mac).Stopped != "" })
	if told := s.leadTold(t); len(told) != 2 || !strings.Contains(told[0], "sends nothing") || !strings.Contains(told[1], "are refused here") {
		t.Fatalf("the lead was told %q", told)
	}
}

func TestAnOwnerEventThisHostPulledPastButLacksIsReported(t *testing.T) {
	s := shareLedger(t)
	if _, err := s.mac.reg.WriteDB().Exec(`DELETE FROM ledger_events WHERE project_key=? AND owner_seq=?`, widgetKey, s.head(t)-1); err != nil {
		t.Fatal(err)
	}
	s.mac.daemon.ledgerStore().Forget(widgetKey)
	s.sync(t)
	if view := syncViewOf(t, s.mac); !strings.Contains(view.Held, "holds events this host lacks") {
		t.Fatalf("sync status: %+v", view)
	}
	if told := s.leadTold(t); len(told) != 1 {
		t.Fatalf("the lead was told %q", told)
	}
}

func ageLastEvent(t *testing.T, s sharedLedger) {
	t.Helper()
	head := s.head(t)
	old := time.Now().Add(-8 * 24 * time.Hour).UTC().Format("2006-01-02T15:04:05Z")
	s.whileNotSyncing(func() {
		for node, column := range map[*federationNode]string{s.owner: "seq", s.mac: "owner_seq"} {
			if _, err := node.reg.WriteDB().Exec(`UPDATE ledger_events SET created_at=? WHERE project_key=? AND `+column+`=?`, old, widgetKey, head); err != nil {
				t.Fatal(err)
			}
			node.daemon.ledgerStore().Forget(widgetKey)
		}
	})
}

func TestThePersonTakesTheVersionOfAnOwnerThatLostTooMuch(t *testing.T) {
	s := shareLedger(t)
	s.restoreOwner(t, 2)
	s.sync(t)
	plan, err := s.mac.daemon.acceptLedgerOwner(context.Background(), daemonapi.LedgerAcceptOwnerRequest{ProjectKey: widgetKey})
	if err != nil || plan.Done || plan.Events == 0 || !slices.Contains(ledgerFiles(t, s.mac), plan.File[strings.LastIndex(plan.File, "/")+1:]) {
		t.Fatalf("plan %+v, %v", plan, err)
	}
	if view := syncViewOf(t, s.mac); view.Stopped == "" || len(view.SetAside) != 0 {
		t.Fatalf("asking alone changed the ledger: %+v", view)
	}
	done, err := s.mac.daemon.acceptLedgerOwner(context.Background(), daemonapi.LedgerAcceptOwnerRequest{ProjectKey: widgetKey, File: plan.File})
	if err != nil || !done.Done {
		t.Fatalf("accept %+v, %v", done, err)
	}
	s.sync(t)
	sameLedgerOnBothHosts(t, widgetKey, s.mac, s.owner)
	if view := syncViewOf(t, s.mac); view.Stopped != "" || view.Log != "match" || len(view.SetAside) != 1 || view.SetAside[0].Events != plan.Events {
		t.Fatalf("sync status after accepting: %+v", view)
	}
}

func TestTheSameEventWithOtherContentIsReportedAndNothingChanges(t *testing.T) {
	s := shareLedger(t)
	changed := s.head(t) - 1
	if _, err := s.mac.reg.WriteDB().Exec(`UPDATE ledger_events SET payload=CAST(payload AS TEXT)||' ' WHERE project_key=? AND owner_seq=?`, widgetKey, changed); err != nil {
		t.Fatal(err)
	}
	s.mac.daemon.ledgerStore().Forget(widgetKey)
	before, _ := eventLog(t, widgetKey, s.mac.reg, "owner_seq")
	words := capturePrompt(t, s.mac, "local-a", "p-held", "words while they differ")
	s.sync(t)
	s.sync(t)
	view := syncViewOf(t, s.mac)
	if view.Held == "" || view.Stopped != "" || view.FirstDiff != changed || view.Lag != nil {
		t.Fatalf("sync status: %+v", view)
	}
	if after, _ := eventLog(t, widgetKey, s.mac.reg, "owner_seq"); after != before || len(ledgerFiles(t, s.mac)) != 0 {
		t.Fatal("a difference no restore explains changed the paired host's log")
	}
	if n := countEvents(t, s.owner.reg, ledger.EventUtterance, words); n != 0 {
		t.Fatal("words were sent while the logs differ")
	}
	if told := s.leadTold(t); len(told) != 1 {
		t.Fatalf("the lead was told %q", told)
	}
}

func TestARepairCutShortBeforeTheLogChangedRunsAgainWithTheSameFile(t *testing.T) {
	s := shareLedger(t)
	backup := s.head(t)
	s.add(t, s.mac, "local-a", "made after the backup")
	var left []string
	s.restoreOwner(t, backup, func() {
		found, err := s.mac.daemon.ledgerDivergence(context.Background(), s.host, widgetKey, backup+1)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := s.mac.daemon.writeLedgerSetAside(widgetKey, s.host, found.Repair()); err != nil {
			t.Fatal(err)
		}
		left = ledgerFiles(t, s.mac)
		if view := syncViewOf(t, s.mac); len(left) != 1 || len(view.SetAside) != 0 {
			t.Fatalf("files %v, status %+v before the log changed", left, view)
		}
	})
	s.forgetState(t)
	testkit.Eventually(t, "the restarted daemon to finish the repair", 20*time.Second, func() bool {
		s.sync(t)
		view := syncViewOf(t, s.mac)
		return view.Log == "match" && len(view.SetAside) == 1
	})
	sameLedgerOnBothHosts(t, widgetKey, s.mac, s.owner)
	if files := ledgerFiles(t, s.mac); !slices.Equal(files, left) {
		t.Fatalf("the repair wrote %v, the interrupted one %v", files, left)
	}
}

func TestTheLedgerPageShowsADifferenceInsteadOfHowFarBehind(t *testing.T) {
	s := shareLedger(t)
	s.restoreOwner(t, 0)
	s.sync(t)
	board, err := s.mac.daemon.ledgerRead(widgetKey, ledger.ReadRequest{})
	if err != nil {
		t.Fatal(err)
	}
	sync := board["sync"].(map[string]any)
	if _, behind := sync["behind"]; behind || sync["log"] != "mismatch" || !strings.Contains(sync["error"].(string), "is stopped") {
		t.Fatalf("the ledger page's sync: %v", sync)
	}
}

func TestAStoppedLedgerGoesOnOnceTheOwnerHasItsEventsBack(t *testing.T) {
	s := shareLedger(t)
	if _, err := s.owner.reg.WriteDB().Exec(`CREATE TABLE newer_backup AS SELECT * FROM ledger_events`); err != nil {
		t.Fatal(err)
	}
	s.restoreOwner(t, 0)
	s.sync(t)
	if view := syncViewOf(t, s.mac); view.Stopped == "" {
		t.Fatalf("sync status: %+v", view)
	}
	if _, err := s.owner.reg.WriteDB().Exec(`INSERT INTO ledger_events SELECT * FROM newer_backup`); err != nil {
		t.Fatal(err)
	}
	s.owner.daemon.ledgerStore().Forget(widgetKey)
	capturePrompt(t, s.mac, "local-a", "p-again", "words after the newer backup")
	s.sync(t)
	sameLedgerOnBothHosts(t, widgetKey, s.mac, s.owner)
	if view := syncViewOf(t, s.mac); view.Stopped != "" || view.Log != "match" {
		t.Fatalf("sync status: %+v", view)
	}
}
