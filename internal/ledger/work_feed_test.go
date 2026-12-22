package ledger_test

import (
	"encoding/json"
	"fmt"
	"maps"
	"slices"
	"sync"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/apitime"
	"github.com/zm2231/agenthail/internal/ledger"
)

type workPage struct {
	Work        []json.RawMessage `json:"work"`
	Removed     []string          `json:"removed"`
	Partial     *bool             `json:"partial"`
	Version     string            `json:"version"`
	NextCursor  string            `json:"nextCursor"`
	PhaseLabels map[string]string `json:"phaseLabels"`
}

func readWork(t *testing.T, s *ledger.Store, key, since, cursor string, limit int) workPage {
	t.Helper()
	result, err := s.Read(key, ledger.ReadRequest{View: "work", Since: since, Cursor: cursor, Limit: limit, Budget: 1 << 20})
	if err != nil {
		t.Fatal(err)
	}
	body, err := apitime.Marshal(result)
	if err != nil {
		t.Fatal(err)
	}
	var page workPage
	if err := json.Unmarshal(body, &page); err != nil {
		t.Fatal(err)
	}
	return page
}

func rowID(t *testing.T, raw json.RawMessage) string {
	t.Helper()
	var row struct {
		ID string `json:"id"`
	}
	if err := json.Unmarshal(raw, &row); err != nil || row.ID == "" {
		t.Fatalf("row %s has no id: %v", raw, err)
	}
	return row.ID
}

type workClient struct {
	key     string
	limit   int
	rows    map[string]string
	labels  map[string]string
	version string
	full    int
}

func (c *workClient) sync(t *testing.T, s *ledger.Store, between func(page int)) {
	t.Helper()
	since := c.version
	for {
		page := readWork(t, s, c.key, since, "", c.limit)
		partial := page.Partial != nil && *page.Partial
		first, rows := page, maps.Clone(c.rows)
		if !partial {
			c.full++
			rows, since = map[string]string{}, ""
		}
		for _, id := range page.Removed {
			delete(rows, id)
		}
		restart := false
		for n := 1; ; n++ {
			for _, raw := range page.Work {
				rows[rowID(t, raw)] = string(raw)
			}
			if page.NextCursor == "" {
				break
			}
			if between != nil {
				between(n)
			}
			page = readWork(t, s, c.key, since, page.NextCursor, c.limit)
			if partial && (page.Partial == nil || !*page.Partial) {
				restart = true
				break
			}
		}
		if restart {
			since = ""
			continue
		}
		c.rows, c.labels, c.version = rows, first.PhaseLabels, first.Version
		return
	}
}

func freshWork(t *testing.T, s *ledger.Store, key string) *workClient {
	t.Helper()
	fresh := &workClient{key: key, limit: 100}
	fresh.sync(t, s, nil)
	return fresh
}

func (c *workClient) matches(t *testing.T, step string, fresh *workClient) {
	t.Helper()
	for id, want := range fresh.rows {
		if got := c.rows[id]; got != want {
			t.Fatalf("after %s, %s reads\n%s\nwant\n%s", step, id, got, want)
		}
	}
	for id := range c.rows {
		if _, held := fresh.rows[id]; !held {
			t.Fatalf("after %s, the copy still holds %s", step, id)
		}
	}
	if !maps.Equal(c.labels, fresh.labels) {
		t.Fatalf("after %s, phase labels %v, want %v", step, c.labels, fresh.labels)
	}
}

type workStep struct {
	name string
	do   func()
}

func everyKindOfWrite(t *testing.T, s *ledger.Store) []workStep {
	const other = "reviewer"
	w := func(name string, req ledger.WorkRequest) workStep {
		return workStep{name, func() { t.Helper(); work(t, s, req) }}
	}
	edit := func(name, id string, change ledger.WorkChange) workStep {
		return w(name, ledger.WorkRequest{Action: ledger.WorkEdit, ItemID: id, Change: change})
	}
	text, priority := "renamed", "P0"
	steps := []workStep{
		{"captured words", func() { capture(t, s, project, "claude-prompt:scope", "bugs need a demo") }},
		w("a parent", ledger.WorkRequest{Action: ledger.WorkAdd, Text: "parent one"}),
		w("a second parent", ledger.WorkRequest{Action: ledger.WorkAdd, Text: "parent two"}),
		w("a child", ledger.WorkRequest{Action: ledger.WorkAdd, Text: "child", Fields: ledger.WorkFields{Parent: "widget-W1"}}),
		w("a blocker", ledger.WorkRequest{Action: ledger.WorkAdd, Text: "blocker"}),
		w("work on the ask", ledger.WorkRequest{Action: ledger.WorkAdd, ClauseID: "widget-C1", Text: "asked for", Fields: ledger.WorkFields{Type: ledger.WorkBug}}),
		edit("a rename", "widget-W3", ledger.WorkChange{Text: &text}),
		edit("a priority and labels", "widget-W3", ledger.WorkChange{Priority: &priority, AddLabels: []string{"ui"}}),
		edit("a move to another parent", "widget-W3", ledger.WorkChange{Parent: ptr("widget-W2")}),
		edit("a move to no parent", "widget-W3", ledger.WorkChange{Parent: ptr("")}),
		edit("a move back", "widget-W3", ledger.WorkChange{Parent: ptr("widget-W1")}),
		w("a dependency", ledger.WorkRequest{Action: ledger.WorkDep, ItemID: "widget-W3", DependsOn: "widget-W4"}),
		w("no dependency", ledger.WorkRequest{Action: ledger.WorkUndep, ItemID: "widget-W3", DependsOn: "widget-W4"}),
		w("the dependency again", ledger.WorkRequest{Action: ledger.WorkDep, ItemID: "widget-W3", DependsOn: "widget-W4"}),
		w("the blocker closed", ledger.WorkRequest{Action: ledger.WorkClose, ItemID: "widget-W4", Reason: "obsolete: gone"}),
		w("a claim", ledger.WorkRequest{Action: ledger.WorkClaim, ItemID: "widget-W3", SessionID: holder}),
		w("a log", ledger.WorkRequest{Action: ledger.WorkLog, ItemID: "widget-W3", SessionID: holder, Text: "under way"}),
		w("a verify log", ledger.WorkRequest{Action: ledger.WorkLog, ItemID: "widget-W3", SessionID: holder, Text: "checking", LogType: ledger.LogVerify}),
		{"an opened pull request", func() {
			watcherLogs(t, s, "widget-W3", ledger.PROpened, "https://example.com/pull/1")
		}},
		w("a comment", ledger.WorkRequest{Action: ledger.WorkComment, ItemID: "widget-W3", Text: "noted"}),
		w("a proof step", ledger.WorkRequest{Action: ledger.WorkProof, ItemID: "widget-W3", SessionID: holder, Proof: &ledger.ProofWrite{Op: ledger.ProofAdd, OperationID: "op-1", Step: importChecked}}),
		w("a block", ledger.WorkRequest{Action: ledger.WorkBlock, ItemID: "widget-W3", SessionID: holder, Reason: "waiting"}),
		w("an unblock", ledger.WorkRequest{Action: ledger.WorkUnblock, ItemID: "widget-W3", SessionID: holder}),
		w("a claim after it", ledger.WorkRequest{Action: ledger.WorkClaim, ItemID: "widget-W3", SessionID: holder}),
		w("a brief", ledger.WorkRequest{Action: ledger.WorkBrief, ItemID: "widget-W3", SessionID: holder, Brief: plainBrief()}),
		w("a submit", ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: "widget-W3", SessionID: holder}),
		w("a reject", ledger.WorkRequest{Action: ledger.WorkReject, ItemID: "widget-W3", SessionID: other, Reason: "one more case"}),
		w("a second submit", ledger.WorkRequest{Action: ledger.WorkSubmit, ItemID: "widget-W3", SessionID: holder}),
		w("an approve", ledger.WorkRequest{Action: ledger.WorkApprove, ItemID: "widget-W3", SessionID: other}),
		w("a reopen", ledger.WorkRequest{Action: ledger.WorkReopen, ItemID: "widget-W3", Reason: "came back"}),
		w("a park", ledger.WorkRequest{Action: ledger.WorkPark, ItemID: "widget-W3", SessionID: holder, Park: &ledger.Park{Kind: ledger.ParkLater, Why: "after the release"}}),
		w("an unpark", ledger.WorkRequest{Action: ledger.WorkUnpark, ItemID: "widget-W3", SessionID: holder}),
		w("a delete", ledger.WorkRequest{Action: ledger.WorkDelete, ItemID: "widget-W3", Reason: "a repeat"}),
		w("an undelete", ledger.WorkRequest{Action: ledger.WorkRestore, ItemID: "widget-W3"}),
		w("a claim to hand off", ledger.WorkRequest{Action: ledger.WorkClaim, ItemID: "widget-W3", SessionID: holder}),
		w("a handoff", ledger.WorkRequest{Action: ledger.WorkHandoff, ItemID: "widget-W3", SessionID: holder, Handoff: ledger.Handoff{Done: []string{"a"}, Remaining: []string{"b"}}}),
		{"a phase label", func() {
			if _, err := s.SetPhaseLabels(ledger.PhaseLabelsRequest{ProjectKey: project, SessionID: "s1", Labels: map[string]string{"build": "Making"}}, time.Now()); err != nil {
				t.Fatal(err)
			}
		}},
		w("a section bugs must now have", ledger.WorkRequest{Action: ledger.WorkProcedure, AsLead: true, Fields: ledger.WorkFields{Type: ledger.WorkBug}, Procedure: []string{"demo"}}),
		w("a scoped bug", ledger.WorkRequest{Action: ledger.WorkScope, AsLead: true, ItemID: "widget-W5", Scope: &ledger.ScopeWrite{Sections: map[string]string{"demo": "shown"}}}),
		{"an example on the ask", func() {
			attach(t, s, ledger.AttachRequest{As: ledger.AsExample, To: "widget-A1", Source: ledger.SourceProposed, SessionID: "helper", Clauses: []string{"empty search"},
				Readings: []ledger.ExampleReading{{Reading: "all", Predicts: "every row"}, {Reading: "none", Predicts: "no rows"}}})
		}},
		{"the example rejected", func() {
			capture(t, s, project, "claude-prompt:no", "no, not that case")
			attach(t, s, ledger.AttachRequest{UtteranceID: "claude-prompt:no", As: ledger.AsReacts, To: "widget-C2"})
		}},
		w("a claim to ask about", ledger.WorkRequest{Action: ledger.WorkClaim, ItemID: "widget-W1", SessionID: holder}),
		{"a question on an item", func() { raiseOnWidget(t, s, "ask-1") }},
		{"its answer", func() {
			if err := s.ResolveItemQuestion(ledger.ItemQuestionResolve{ProjectKey: project, SessionID: holder, AskHostID: "host-a", AskID: "ask-1", Answer: "March", By: "lead", Outcome: ledger.ItemQuestionAnswered}, time.Now()); err != nil {
				t.Fatal(err)
			}
		}},
		w("a feature", ledger.WorkRequest{Action: ledger.WorkAdd, Text: "Search finds what you typed", Fields: ledger.WorkFields{Type: ledger.WorkFeature}}),
		w("the feature claimed", ledger.WorkRequest{Action: ledger.WorkClaim, ItemID: "widget-W6"}),
		w("a part of the feature", ledger.WorkRequest{Action: ledger.WorkAdd, Text: "Search as you type", Fields: ledger.WorkFields{Type: ledger.WorkBug, Parent: "widget-W6"}}),
		{"the feature scoped", func() { scopeAll(t, s, "widget-W6", "s1") }},
		{"imported work", func() {
			importWork(t, s, ledger.WorkImportRequest{Items: []ledger.WorkImport{{ImportedFrom: "td:td-1", Text: "old item", State: ledger.WorkDone, CreatedAt: time.Date(2026, 7, 1, 0, 0, 0, 0, time.UTC)}}})
		}},
		{"found work linked to a second ask", func() {
			capture(t, s, project, "claude-prompt:2", "and export")
			attach(t, s, ledger.AttachRequest{UtteranceID: "claude-prompt:2", As: ledger.AsNewAsk, To: "widget-G1", Clauses: []string{"export results"}})
			work(t, s, ledger.WorkRequest{Action: ledger.WorkLink, ItemID: "widget-W2", ClauseID: "widget-C3"})
		}},
		w("work added under the second ask", ledger.WorkRequest{Action: ledger.WorkAdd, ClauseID: "widget-C3", Text: "csv"}),
		{"words that touch no work reclassified", func() { reclassify(t, s, "claude-prompt:scope") }},
		{"the second ask retracted", func() { reclassify(t, s, "claude-prompt:2") }},
	}
	return steps
}

func reclassify(t *testing.T, s *ledger.Store, ref string) {
	t.Helper()
	if done, err := s.ReclassifyUtterance(project, ref, "scheduled", time.Now()); err != nil || !done {
		t.Fatalf("reclassify %s: %v %v", ref, done, err)
	}
}

func workVersion(t *testing.T, s *ledger.Store, key string) string {
	t.Helper()
	version, err := s.WorkVersion(key, "")
	if err != nil {
		t.Fatal(err)
	}
	return version
}

func TestAClientThatReadsOnlyChangesHoldsWhatAFullReadServes(t *testing.T) {
	for _, limit := range []int{1, 2, 100} {
		t.Run(fmt.Sprintf("pages of %d", limit), func(t *testing.T) {
			db := openTestDB(t)
			s := ledger.NewCachedStore(db, db)
			searchAsk(t, s)
			client, paging := &workClient{key: project, limit: limit}, &workClient{key: project, limit: limit}
			client.sync(t, s, nil)
			paging.sync(t, s, nil)
			before, version, gone := freshWork(t, ledger.NewCachedStore(db, db), project), workVersion(t, s, project), 0
			steps := everyKindOfWrite(t, s)
			for i, step := range steps {
				step.do()
				if i%2 == 0 && i+1 < len(steps) {
					moved := false
					paging.sync(t, s, func(int) {
						if !moved {
							moved = true
							steps[i+1].do()
							steps[i+1].do = func() {}
						}
					})
				} else {
					paging.sync(t, s, nil)
				}
				fresh := freshWork(t, ledger.NewCachedStore(db, db), project)
				now := workVersion(t, s, project)
				if now == version && (!maps.Equal(before.rows, fresh.rows) || !maps.Equal(before.labels, fresh.labels)) {
					t.Fatalf("%s changed the work view and left the version at %s", step.name, version)
				}
				client.sync(t, s, nil)
				client.matches(t, step.name, fresh)
				paging.sync(t, s, nil)
				paging.matches(t, step.name, fresh)
				for id := range before.rows {
					if _, held := fresh.rows[id]; !held {
						gone++
					}
				}
				before, version = fresh, now
			}
			if client.full != 1 || paging.full != 1 {
				t.Fatalf("the clients read everything %d and %d times, want once each", client.full, paging.full)
			}
			if gone == 0 {
				t.Fatal("no step made an item leave the ledger")
			}
		})
	}
}

func TestAReplicaClientFollowsASyncThatReordersEvents(t *testing.T) {
	mac, owner := newSyncHost(t), newSyncHost(t)
	goal(t, owner.store, "Search")
	foundItems(t, owner.store, "one", "two", "three")
	adopt(t, project, mac, owner)
	client := &workClient{key: project, limit: 2}
	client.sync(t, mac.store, nil)
	note := func(s *ledger.Store, id, text string) {
		work(t, s, ledger.WorkRequest{Action: ledger.WorkComment, ItemID: id, Text: text})
	}
	for round := range 4 {
		version := workVersion(t, mac.store, project)
		note(mac.store, "widget-W1", fmt.Sprintf("replica %d", round))
		client.sync(t, mac.store, nil)
		note(owner.store, "widget-W1", fmt.Sprintf("owner %d", round))
		note(owner.store, "widget-W3", fmt.Sprintf("owner %d", round))
		syncOnce(t, project, mac, owner)
		client.sync(t, mac.store, nil)
		client.matches(t, "a sync", freshWork(t, ledger.NewCachedStore(mac.db, mac.db), project))
		client.matches(t, "a sync", freshWork(t, owner.store, project))
		if workVersion(t, mac.store, project) == version {
			t.Fatal("a sync changed rows and left the version")
		}
	}
	if client.full != 1 {
		t.Fatalf("the replica's client read everything %d times", client.full)
	}
}

func TestAChangeAndARemovalBetweenPagesReachTheNextRead(t *testing.T) {
	for _, partial := range []bool{false, true} {
		t.Run(fmt.Sprintf("partial %v", partial), func(t *testing.T) {
			db := openTestDB(t)
			s := ledger.NewCachedStore(db, db)
			searchAsk(t, s)
			capture(t, s, project, "claude-prompt:2", "and export")
			attach(t, s, ledger.AttachRequest{UtteranceID: "claude-prompt:2", As: ledger.AsNewAsk, To: "widget-G1", Clauses: []string{"export results"}})
			work(t, s, ledger.WorkRequest{Action: ledger.WorkAdd, ClauseID: "widget-C2", Text: "leaves from the first page"})
			items(t, s, "changes on the first page", "stays", "last")
			work(t, s, ledger.WorkRequest{Action: ledger.WorkAdd, ClauseID: "widget-C2", Text: "leaves from a later page"})
			client := &workClient{key: project, limit: 2}
			if partial {
				client.sync(t, s, nil)
				for _, id := range []string{"widget-W1", "widget-W2", "widget-W3", "widget-W4", "widget-W5"} {
					work(t, s, ledger.WorkRequest{Action: ledger.WorkComment, ItemID: id, Text: "noted"})
				}
			}
			pages := 0
			client.sync(t, s, func(page int) {
				pages++
				if page == 1 {
					work(t, s, ledger.WorkRequest{Action: ledger.WorkComment, ItemID: "widget-W2", Text: "between pages"})
					reclassify(t, s, "claude-prompt:2")
				}
			})
			if pages == 0 {
				t.Fatal("the read had one page")
			}
			page := readWork(t, s, project, client.version, "", 100)
			if page.Partial == nil || !*page.Partial || !slices.Contains(page.Removed, "widget-W1") || !slices.Contains(page.Removed, "widget-W5") || len(page.Work) != 1 || rowID(t, page.Work[0]) != "widget-W2" {
				t.Fatalf("the next read holds %+v, want the change and both removals", page)
			}
			client.sync(t, s, nil)
			client.matches(t, "a change and removals between pages", freshWork(t, ledger.NewCachedStore(db, db), project))
		})
	}
}

func TestAVersionThisStoreDoesNotKnowGetsAFullRead(t *testing.T) {
	db := openTestDB(t)
	s := ledger.NewCachedStore(db, db)
	early := workVersion(t, s, project)
	searchAsk(t, s)
	items(t, s, "one", "two", "three")
	if page := readWork(t, s, project, "", "", 2); page.Partial != nil || page.Version == "" {
		t.Fatalf("a read without since answered %+v, want a version and nothing about partial", page)
	}
	client := &workClient{key: project, limit: 2}
	client.sync(t, s, nil)
	restarted := ledger.NewCachedStore(db, db)
	for _, since := range []string{early, client.version + "0", client.version, "nonsense", "nonsense.1", "."} {
		from := s
		if since == client.version {
			from = restarted
		}
		if page := readWork(t, from, project, since, "", 100); page.Partial == nil || *page.Partial || len(page.Work) != 3 {
			t.Fatalf("since %q answered %+v, want every item marked as not partial", since, page)
		}
	}

	restart := func(during *workClient, change string) {
		t.Helper()
		full, from := during.full, s
		swapped := ledger.NewCachedStore(db, db)
		since, page := during.version, workPage{}
		page = readWork(t, from, project, since, "", 2)
		if page.NextCursor == "" {
			t.Fatal("the read had one page")
		}
		later := readWork(t, swapped, project, since, page.NextCursor, 2)
		if since != "" && (later.Partial == nil || *later.Partial) {
			t.Fatalf("a later page after a restart answered %+v, want it marked as not partial", later)
		}
		during.version = page.Version
		work(t, s, ledger.WorkRequest{Action: ledger.WorkComment, ItemID: "widget-W1", Text: change})
		during.sync(t, swapped, nil)
		if during.full != full+1 {
			t.Fatalf("a restart midway led to %d full reads, want one", during.full-full)
		}
		during.matches(t, "a restart midway", freshWork(t, ledger.NewCachedStore(db, db), project))
	}
	restart(&workClient{key: project, limit: 2}, "after a full read was cut")
	client.sync(t, s, nil)
	for _, id := range []string{"widget-W1", "widget-W2", "widget-W3"} {
		work(t, s, ledger.WorkRequest{Action: ledger.WorkComment, ItemID: id, Text: "noted"})
	}
	restart(client, "after a partial read was cut")
}

func TestReadsAtOnceAgreeOnOneVersionPerChange(t *testing.T) {
	db := openTestDB(t)
	s := ledger.NewCachedStore(db, db)
	searchAsk(t, s)
	items(t, s, "one", "two", "three")
	client := freshWork(t, s, project)
	for round := range 5 {
		work(t, s, ledger.WorkRequest{Action: ledger.WorkComment, ItemID: "widget-W2", Text: fmt.Sprint("note ", round)})
		versions := make([]string, 8)
		var group sync.WaitGroup
		for i := range versions {
			group.Go(func() {
				if result, err := s.Read(project, ledger.ReadRequest{View: "work"}); err == nil {
					versions[i], _ = result["version"].(string)
				}
			})
		}
		group.Wait()
		if versions[0] == "" || versions[0] == client.version || len(slices.Compact(versions)) != 1 {
			t.Fatalf("one change was read as versions %v after %s", versions, client.version)
		}
		if page := readWork(t, s, project, client.version, "", 100); len(page.Work) != 1 {
			t.Fatalf("one change came back as %d rows", len(page.Work))
		}
		client.sync(t, s, nil)
	}
}

func TestALedgerMovedToAnotherKeyIsReadUnderItsNewKeyOnly(t *testing.T) {
	const moved = "shared:widget"
	db := openTestDB(t)
	s := ledger.NewCachedStore(db, db)
	searchAsk(t, s)
	items(t, s, "one", "two")
	old, target := &workClient{key: project, limit: 100}, &workClient{key: moved, limit: 100}
	old.sync(t, s, nil)
	target.sync(t, s, nil)
	if _, err := db.Exec(`UPDATE ledger_events SET project_key=? WHERE project_key=?`, moved, project); err != nil {
		t.Fatal(err)
	}
	s.Forget(project, moved)
	old.sync(t, s, nil)
	target.version = old.version
	target.sync(t, s, nil)
	if len(old.rows) != 0 || len(target.rows) != 2 {
		t.Fatalf("after the move the old key holds %d items and the new one %d, want 0 and 2", len(old.rows), len(target.rows))
	}
	target.matches(t, "a move", freshWork(t, ledger.NewCachedStore(db, db), moved))
}

func TestSinceReadsOnlyTheUnfilteredWorkView(t *testing.T) {
	s := newStore(t)
	searchAsk(t, s)
	version := freshWork(t, s, project).version
	for _, req := range []ledger.ReadRequest{{View: "goals", Since: version}, {Since: version}, {View: "work", Since: version, Work: &ledger.WorkQuery{}}} {
		if _, err := s.Read(project, req); err == nil {
			t.Fatalf("%+v was answered", req)
		}
	}
}
