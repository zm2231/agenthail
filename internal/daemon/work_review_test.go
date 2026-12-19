package daemon

import (
	"context"
	"fmt"
	"net/http"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/modelcontextprotocol/go-sdk/mcp"
	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/testkit"
)

func (f *mcpAnswerFixture) submitWork(t *testing.T, text string) (string, string) {
	t.Helper()
	store, key := f.d.ledgerStore(), ledgerKeyAt(t, f.r, f.surface.sessions["worker"].Cwd)
	added, err := store.Work(ledger.WorkRequest{ProjectKey: key, SessionID: "worker", Action: ledger.WorkAdd, Text: text}, time.Now())
	if err != nil {
		t.Fatal(err)
	}
	id := added.Item.ID
	steps := []ledger.WorkRequest{
		{Action: ledger.WorkClaim},
		{Action: ledger.WorkProof, Proof: &ledger.ProofWrite{Op: ledger.ProofAdd, OperationID: "step-1", Step: ledger.ProofStep{Title: "totals match", Expected: "the March totals", Observed: "they match", Outcome: ledger.ProofPass}}},
		{Action: ledger.WorkSubmit},
	}
	for _, step := range steps {
		step.ProjectKey, step.SessionID, step.ItemID = key, "worker", id
		if _, err := store.Work(step, time.Now()); err != nil {
			t.Fatal(err)
		}
	}
	return key, id
}

func (f *mcpAnswerFixture) askedWork(t *testing.T, words, text string) (string, string) {
	t.Helper()
	return f.askedWorkHeldBy(t, "worker", words, text)
}

func (f *mcpAnswerFixture) askedWorkHeldBy(t *testing.T, holder, words, text string) (string, string) {
	t.Helper()
	store, key := f.d.ledgerStore(), ledgerKeyAt(t, f.r, f.surface.sessions["worker"].Cwd)
	ref := "claude-prompt:" + text
	if _, _, err := store.RecordUtterance(ledger.Utterance{ProjectKey: key, Ref: ref, SpeakerID: surface.PersonSessionID, TargetID: "worker", Text: words, At: time.Now(), CapturedBy: ledger.CapturedByHook}); err != nil {
		t.Fatal(err)
	}
	if _, err := store.Attach(ledger.AttachRequest{ProjectKey: key, SessionID: "worker", UtteranceID: ref, As: ledger.AsNewAsk, Clauses: []string{text}}); err != nil {
		t.Fatal(err)
	}
	board, err := store.Board(key)
	if err != nil {
		t.Fatal(err)
	}
	clauses := board.ClausesOwnedBy("worker")
	asked := slices.IndexFunc(clauses, func(c ledger.Clause) bool { return c.Text == text })
	if asked < 0 {
		t.Fatalf("no clause %q among %+v", text, clauses)
	}
	added, err := store.Work(ledger.WorkRequest{ProjectKey: key, SessionID: "worker", Action: ledger.WorkAdd, ClauseID: clauses[asked].ID, Text: text}, time.Now())
	if err != nil {
		t.Fatal(err)
	}
	id := added.Item.ID
	for _, action := range []ledger.WorkAction{ledger.WorkClaim, ledger.WorkSubmit} {
		if _, err := store.Work(ledger.WorkRequest{ProjectKey: key, SessionID: holder, Action: action, ItemID: id}, time.Now()); err != nil {
			t.Fatal(err)
		}
	}
	return key, id
}

func batchOn(page decisionsPage) (decisionItem, bool) {
	for _, item := range page.Decisions {
		if item.Kind == decisionReview {
			return item, true
		}
	}
	return decisionItem{}, false
}

func hasBatch(page decisionsPage) bool {
	_, ok := batchOn(page)
	return ok
}

func reviewed(batch decisionItem) []string {
	var ids []string
	for _, review := range batch.Reviews {
		ids = append(ids, review.WorkItem)
	}
	return ids
}

func heldItems(page decisionsPage) []string {
	var ids []string
	for _, held := range page.LeadHandling {
		if held.WorkItem != "" {
			ids = append(ids, held.WorkItem)
		}
	}
	return ids
}

func (f *mcpAnswerFixture) sweepReviews(t *testing.T) decisionsPage {
	t.Helper()
	f.d.discoverCatalog(t.Context())
	f.d.sweepReviewPushes(t.Context())
	f.d.background.wait()
	return freshDecisions(t, f.d)
}

func reviewPass(t *testing.T, session *mcp.ClientSession, itemID, reason string) (map[string]any, bool) {
	t.Helper()
	return callMCP(t, session, "agenthail_ledger_write", map[string]any{"op": "work", "clientRequestId": "pass-" + itemID + "-" + reason, "request": map[string]any{"action": "review-pass", "itemId": itemID, "reason": reason}})
}

func (f *mcpAnswerFixture) review(t *testing.T, p principal, key, verdict, note string, itemIDs ...string) actionReply {
	t.Helper()
	return f.d.doAction(t.Context(), p, dashboardActionRequest{Action: workReviewAction, LedgerKey: key, WorkItems: itemIDs, Verdict: verdict, Note: note})
}

func (f *mcpAnswerFixture) told(t *testing.T, kind, key, id string) bool {
	t.Helper()
	used, err := f.r.DeliveryKeyUsed(fmt.Sprintf("%s:%s:%s:%d", kind, key, id, f.workItem(t, key, id).InReviewSince().UnixMilli()))
	if err != nil {
		t.Fatal(err)
	}
	return used
}

func TestWithoutALeadThePersonsReviewsArriveAsOneBatchThatPushesOnceWhenItOpens(t *testing.T) {
	f := newMCPAnswerFixture(t)
	pushes := newPushRecorder(t, f.r)
	key, first := f.submitWork(t, "Import the March export")

	batch, ok := batchOn(f.sweepReviews(t))
	if !ok || batch.Key != "review:"+key || batch.Group != decisionReview || batch.LedgerKey != key || batch.ProjectID != "p-answer" || batch.Reason != "1 to review" || batch.Answerable {
		t.Fatalf("batch = %+v", batch)
	}
	if review := batch.Reviews[0]; review.WorkItem != first || review.Title != "Import the March export" || review.Holder != "worker" || review.Brief != nil ||
		review.Phase != ledger.PhaseCheck || review.Proof == nil || *review.Proof != (ledger.ProofCounts{Pass: 1}) {
		t.Fatalf("review = %+v", review)
	}
	if push := pushes.all(workReviewEvent); len(push) != 1 || push[0]["message"] != "Import the March export is ready for your review" {
		t.Fatalf("the batch pushed %+v", push)
	}

	_, second := f.submitWork(t, "Import the April export")
	if batch, _ := batchOn(f.sweepReviews(t)); !slices.Equal(reviewed(batch), []string{first, second}) || batch.Reason != "2 to review" {
		t.Fatalf("the second review did not join the open batch: %+v", batch)
	}
	if count := pushes.count(workReviewEvent); count != 1 {
		t.Fatalf("a review joining an open batch pushed: %d pushes", count)
	}

	person := principal{ID: localDashboardPrincipal, Kind: principalPerson}
	if reply := f.review(t, person, key, reviewApprove, "", first, second); reply.Status != http.StatusOK {
		t.Fatalf("approving the batch answered %d %s", reply.Status, reply.Body)
	}
	if _, open := batchOn(f.sweepReviews(t)); open {
		t.Fatal("an approved batch is still on the decisions page")
	}
	f.submitWork(t, "Import the May export")
	f.sweepReviews(t)
	if count := pushes.count(workReviewEvent); count != 2 {
		t.Fatalf("a batch opened again after it closed pushed %d times in all", count)
	}
}

func TestFoundWorkStaysWithTheLeadAndReachesThePersonOnlyWhenTheLeadPassesItOn(t *testing.T) {
	f := newMCPAnswerFixture(t)
	pushes := newPushRecorder(t, f.r)
	lead := f.asProjectLead(t, "lead")
	_, id := f.submitWork(t, "Import the March export")

	page := f.sweepReviews(t)
	if _, toPerson := batchOn(page); toPerson || !slices.Equal(heldItems(page), []string{id}) || page.LeadHandling[0].HeldBy != "lead" || pushes.count(workReviewEvent) != 0 {
		t.Fatalf("found work in a project with a lead left the lead: %+v, %d pushes", page, pushes.count(workReviewEvent))
	}
	person := principal{ID: localDashboardPrincipal, Kind: principalPerson}
	key := ledgerKeyAt(t, f.r, f.surface.sessions["worker"].Cwd)
	if reply := f.review(t, person, key, reviewApprove, "", id); reply.Status != http.StatusConflict || f.workItem(t, key, id).State != ledger.WorkInReview {
		t.Fatalf("the person approved found work the lead holds: %d %s", reply.Status, reply.Body)
	}
	if out, refused := reviewPass(t, f.worker, id, "I want the person"); !refused {
		t.Fatalf("a worker passed its own review on: %v", out)
	}
	if out, refused := reviewPass(t, lead, id, "Pick the import window"); refused {
		t.Fatalf("the lead could not pass the review on: %v", out)
	}
	page = f.sweepReviews(t)
	if batch, ok := batchOn(page); !ok || !slices.Equal(reviewed(batch), []string{id}) || batch.Reviews[0].Passed != "Pick the import window" || len(heldItems(page)) != 0 {
		t.Fatalf("a passed review is not in the person's batch: %+v", page)
	}
	if count := pushes.count(workReviewEvent); count != 1 {
		t.Fatalf("a passed review pushed %d times", count)
	}

	_, later := f.submitWork(t, "Import the April export")
	if err := f.r.ArchiveSession("lead", time.Now()); err != nil {
		t.Fatal(err)
	}
	if page := f.sweepReviews(t); !slices.Equal(heldItems(page), []string{later}) {
		t.Fatalf("found work fell through to the person when the lead was archived: %+v", page)
	}
}

func TestALedgerChangeThatMovesAReviewPublishesANewDecisionsRevision(t *testing.T) {
	f := newMCPAnswerFixture(t)
	f.asProjectLead(t, "lead")
	key, id := f.submitWork(t, "Import the March export")
	f.d.discoverCatalog(t.Context())
	ctx, cancel := context.WithCancel(t.Context())
	t.Cleanup(cancel)
	go f.d.runDecisionsRevision(ctx)
	testkit.Eventually(t, "the first revision published", 10*time.Second, func() bool { return len(decisionsEvents(t, f.d)) > 0 })
	before, _ := f.d.decisions.current()

	if _, err := f.d.ledgerStore().Work(ledger.WorkRequest{ProjectKey: key, SessionID: "lead", Action: ledger.WorkReviewPass, ItemID: id, Reason: "Pick the import window"}, time.Now()); err != nil {
		t.Fatal(err)
	}
	moved := ownRevision(t, f.d)
	if moved == before {
		t.Fatal("a passed review left the decisions page as it was")
	}
	testkit.Eventually(t, "the passed review's revision published", 10*time.Second, func() bool {
		events := decisionsEvents(t, f.d)
		return events[len(events)-1]["own"] == moved
	})
}

func (f *mcpAnswerFixture) unrelatedSession(t *testing.T, id string) *mcp.ClientSession {
	t.Helper()
	session := surface.Session{ID: id, Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeHost, Status: surface.StatusIdle, Cwd: f.surface.sessions["lead"].Cwd}
	if err := f.r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	return mcpSession(t, f.server, issueMCPToken(t, f.d, session))
}

func ledgerWork(t *testing.T, session *mcp.ClientSession, ref string, request map[string]any) (map[string]any, bool) {
	t.Helper()
	return callMCP(t, session, "agenthail_ledger_write", map[string]any{"op": "work", "clientRequestId": ref, "request": request})
}

func TestTheLeadApprovesAskedWorkForThePersonWithLiveEvidenceAndPassesThemOnlyWhatItCannotDo(t *testing.T) {
	f := newMCPAnswerFixture(t)
	lead := f.asProjectLead(t, "lead")
	key, id := f.askedWork(t, "Can you make search find notes by any word in them?", "search by any word")

	page := f.sweepReviews(t)
	if _, toPerson := batchOn(page); toPerson || !slices.Equal(heldItems(page), []string{id}) {
		t.Fatalf("asked work did not go to the lead: %+v", page)
	}
	if !f.told(t, "review-asked", key, id) || !f.told(t, "review-brief", key, id) {
		t.Fatal("the lead was not told how to approve asked work for the person, or its holder was not asked for a brief")
	}

	if out, refused := ledgerWork(t, lead, "approve-1", map[string]any{"action": "approve", "itemId": id, "asLead": true}); !refused || !strings.Contains(fmt.Sprint(out), "needs a brief that says what was checked live") {
		t.Fatalf("the lead approved asked work with no evidence: %v", out)
	}
	brief := map[string]any{"changed": "Search finds notes by any word in them", "see": "Type a word from a note into search", "checked": "Searched three notes on the live app"}
	if out, refused := ledgerWork(t, f.worker, "brief-1", map[string]any{"action": "brief", "itemId": id, "brief": brief}); refused {
		t.Fatalf("the holder's brief was refused: %v", out)
	}
	step := map[string]any{"op": "add", "operationId": "live-1", "step": map[string]any{"title": "search on the live app", "expected": "notes come up", "observed": "three notes came up", "outcome": "pass"}}
	if out, refused := ledgerWork(t, lead, "proof-1", map[string]any{"action": "proof", "itemId": id, "asLead": true, "proof": step}); refused {
		t.Fatalf("the lead's live check was refused: %v", out)
	}
	if out, refused := ledgerWork(t, lead, "approve-2", map[string]any{"action": "approve", "itemId": id, "asLead": true}); refused {
		t.Fatalf("the lead's approval with evidence was refused: %v", out)
	}
	if item := f.workItem(t, key, id); item.State != ledger.WorkDone || item.Reviewer != "lead" || item.ReviewedFor != ledger.ReviewedForPerson {
		t.Fatalf("asked work approved by the lead = %+v", item)
	}

	_, own := f.askedWorkHeldBy(t, "lead", "Can search show the newest notes first?", "newest notes first")
	f.sweepReviews(t)
	if !f.told(t, "review-self", key, own) || !f.told(t, "review-asked", key, own) {
		t.Fatal("the lead holding asked work was not told both to start a reviewer and how to approve it for the person")
	}

	_, passed := f.askedWork(t, "Pick the colour for the search box", "search box colour")
	if out, refused := ledgerWork(t, lead, "pass-1", map[string]any{"action": "review-pass", "itemId": passed, "reason": "Which colour do you want?"}); refused {
		t.Fatalf("the lead's review-pass was refused: %v", out)
	}
	batch, ok := batchOn(f.sweepReviews(t))
	if !ok || !slices.Equal(reviewed(batch), []string{passed}) || batch.Reviews[0].Passed != "Which colour do you want?" || batch.Reviews[0].Asked != "Pick the colour for the search box" {
		t.Fatalf("the person's batch = %+v", batch)
	}
}

func TestALeadThatHoldsItsOwnWorkIsToldToStartAReviewerAndOnlyItAndSessionsItStartedWriteAsLead(t *testing.T) {
	f := newMCPAnswerFixture(t)
	lead := f.asProjectLead(t, "lead")
	store, key := f.d.ledgerStore(), ledgerKeyAt(t, f.r, f.surface.sessions["lead"].Cwd)
	added, err := store.Work(ledger.WorkRequest{ProjectKey: key, SessionID: "lead", Action: ledger.WorkAdd, Text: "Fix the flaky import test"}, time.Now())
	if err != nil {
		t.Fatal(err)
	}
	id := added.Item.ID
	for _, action := range []ledger.WorkAction{ledger.WorkClaim, ledger.WorkSubmit} {
		if _, err := store.Work(ledger.WorkRequest{ProjectKey: key, SessionID: "lead", Action: action, ItemID: id}, time.Now()); err != nil {
			t.Fatal(err)
		}
	}

	page := f.sweepReviews(t)
	if _, toPerson := batchOn(page); toPerson || !slices.Equal(heldItems(page), []string{id}) {
		t.Fatalf("the lead's own found work left the lead: %+v", page)
	}
	if !f.told(t, "review-self", key, id) {
		t.Fatal("the lead was not told to start a reviewer for its own item")
	}

	step := func(ref string) map[string]any {
		return map[string]any{"op": "add", "operationId": ref, "step": map[string]any{"title": "import on the live app", "expected": "the totals match", "observed": "they match", "outcome": "pass"}}
	}
	stranger := f.unrelatedSession(t, "stranger")
	if out, refused := ledgerWork(t, stranger, "stranger-proof", map[string]any{"action": "proof", "itemId": id, "asLead": true, "proof": step("stranger-proof")}); !refused || !strings.Contains(fmt.Sprint(out), "only the lead") {
		t.Fatalf("a session the lead did not start wrote asLead: %v", out)
	}
	if out, refused := ledgerWork(t, f.worker, "reviewer-proof", map[string]any{"action": "proof", "itemId": id, "asLead": true, "proof": step("reviewer-proof")}); refused {
		t.Fatalf("the reviewer the lead started could not add proof to the lead's item: %v", out)
	}
	_, other := f.submitWork(t, "Import the March export")
	if out, refused := ledgerWork(t, lead, "lead-proof", map[string]any{"action": "proof", "itemId": other, "asLead": true, "proof": step("lead-proof")}); refused {
		t.Fatalf("the lead's proof on an item in review it does not hold was refused: %v", out)
	}
	if proof := f.workItem(t, key, other).Proof; len(proof) != 2 {
		t.Fatalf("proof after the lead's step = %+v", proof)
	}

	if out, refused := ledgerWork(t, f.worker, "worker-self-approve", map[string]any{"action": "approve", "itemId": other, "asLead": true, "byLead": true}); !refused || !strings.Contains(fmt.Sprint(out), "another session reviews it") {
		t.Fatalf("a session the lead started approved its own item by claiming byLead: %v", out)
	}
	if out, refused := ledgerWork(t, f.worker, "worker-pass", map[string]any{"action": "review-pass", "itemId": other, "asLead": true, "reason": "Pick the import window"}); !refused || !strings.Contains(fmt.Sprint(out), "passes a review on to the person") {
		t.Fatalf("a session the lead started passed a review on to the person: %v", out)
	}
	if out, refused := ledgerWork(t, lead, "lead-self-reject", map[string]any{"action": "reject", "itemId": id, "asLead": true, "reason": "the totals are off by one"}); refused {
		t.Fatalf("the lead's rejection of an item it holds was refused: %v", out)
	}
	if item := f.workItem(t, key, id); item.State != ledger.WorkInProgress || item.Assignee != "lead" {
		t.Fatalf("the lead's own item after its rejection = %+v", item)
	}
	if _, err := store.Work(ledger.WorkRequest{ProjectKey: key, SessionID: "lead", Action: ledger.WorkSubmit, ItemID: id}, time.Now()); err != nil {
		t.Fatal(err)
	}
	if out, refused := ledgerWork(t, lead, "lead-self-approve", map[string]any{"action": "approve", "itemId": id, "asLead": true}); refused {
		t.Fatalf("the lead's approval of an item it holds was refused: %v", out)
	}
	if item := f.workItem(t, key, id); item.State != ledger.WorkDone || item.Reviewer != "lead" {
		t.Fatalf("the lead's own item after its approval = %+v", item)
	}
}

func TestThePersonApprovesABatchAcrossHoldersAndSendsBackOneItemInTheirOwnWords(t *testing.T) {
	f := newMCPAnswerFixture(t)
	key, first := f.submitWork(t, "Import the March export")
	store := f.d.ledgerStore()
	added, err := store.Work(ledger.WorkRequest{ProjectKey: key, SessionID: "lead", Action: ledger.WorkAdd, Text: "Import the April export"}, time.Now())
	if err != nil {
		t.Fatal(err)
	}
	second := added.Item.ID
	for _, action := range []ledger.WorkAction{ledger.WorkClaim, ledger.WorkSubmit} {
		if _, err := store.Work(ledger.WorkRequest{ProjectKey: key, SessionID: "lead", Action: action, ItemID: second}, time.Now()); err != nil {
			t.Fatal(err)
		}
	}
	_, third := f.submitWork(t, "Import the May export")
	person := principal{ID: localDashboardPrincipal, Kind: principalPerson}

	if reply := f.review(t, sessionPrincipal("lead"), key, reviewApprove, "", first); reply.Status != http.StatusForbidden {
		t.Fatalf("a session's work-review answered %d %s", reply.Status, reply.Body)
	}
	if reply := f.review(t, person, key, reviewReject, "", third); reply.Status != http.StatusBadRequest {
		t.Fatalf("a send back without a note answered %d %s", reply.Status, reply.Body)
	}
	if reply := f.review(t, person, key, reviewReject, "Both are off", first, third); reply.Status != http.StatusBadRequest {
		t.Fatalf("sending back two items with one note answered %d %s", reply.Status, reply.Body)
	}
	if reply := f.review(t, person, key, reviewApprove, "", first, second); reply.Status != http.StatusOK {
		t.Fatalf("approving two items held by two sessions answered %d %s", reply.Status, reply.Body)
	}
	for _, id := range []string{first, second} {
		if item := f.workItem(t, key, id); item.State != ledger.WorkDone || item.Reviewer != surface.PersonSessionID {
			t.Fatalf("after the approval %s reads %+v", id, item)
		}
	}
	if reply := f.d.doAction(t.Context(), person, dashboardActionRequest{Action: workReviewAction, LedgerKey: key, WorkItem: third, Verdict: reviewReject, Note: "The totals are off"}); reply.Status != http.StatusOK {
		t.Fatalf("a send back naming one workItem answered %d %s", reply.Status, reply.Body)
	}
	if item := f.workItem(t, key, third); item.State != ledger.WorkInProgress || item.Reason != "The totals are off" {
		t.Fatalf("after the send back the item reads %+v", item)
	}
	if reply := f.review(t, person, key, reviewApprove, "", third); reply.Status != http.StatusConflict {
		t.Fatalf("a review of an item out of review answered %d %s", reply.Status, reply.Body)
	}
	if texts := utteranceTexts(t, store, key); !slices.Contains(texts, "Sent back. The totals are off") || !slices.Contains(texts, "Approved.") {
		t.Fatalf("the person's words are not recorded: %q", texts)
	}
}

func TestAnApprovalThatStopsPartWayNamesWhatItApproved(t *testing.T) {
	f := newMCPAnswerFixture(t)
	key, first := f.submitWork(t, "Import the March export")
	store := f.d.ledgerStore()
	added, err := store.Work(ledger.WorkRequest{ProjectKey: key, SessionID: "lead", Action: ledger.WorkAdd, Text: "Import the April export"}, time.Now())
	if err != nil {
		t.Fatal(err)
	}
	second := added.Item.ID
	for _, action := range []ledger.WorkAction{ledger.WorkClaim, ledger.WorkSubmit} {
		if _, err := store.Work(ledger.WorkRequest{ProjectKey: key, SessionID: "lead", Action: action, ItemID: second}, time.Now()); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := store.Work(ledger.WorkRequest{ProjectKey: key, SessionID: "lead", Action: ledger.WorkAdd, Text: "Check the April totals", Fields: ledger.WorkFields{Parent: second}}, time.Now()); err != nil {
		t.Fatal(err)
	}
	person := principal{ID: localDashboardPrincipal, Kind: principalPerson}
	reply := f.review(t, person, key, reviewApprove, "", first, second)
	if reply.Status != http.StatusConflict || !strings.Contains(string(reply.Body), "approved "+first) {
		t.Fatalf("an approval that stopped part way answered %d %s", reply.Status, reply.Body)
	}
	if f.workItem(t, key, first).State != ledger.WorkDone || f.workItem(t, key, second).State != ledger.WorkInReview {
		t.Fatalf("after the partial approval: %s %s, %s %s", first, f.workItem(t, key, first).State, second, f.workItem(t, key, second).State)
	}
}

func (f *mcpAnswerFixture) workItem(t *testing.T, key, id string) ledger.WorkItem {
	t.Helper()
	board, err := f.d.ledgerStore().Board(key)
	if err != nil {
		t.Fatal(err)
	}
	item, _ := board.WorkItem(id)
	return item
}

func TestAFeatureReachesThePersonAsOneReviewWithItsItemsAndOneApprovalFinishesThem(t *testing.T) {
	f := newMCPAnswerFixture(t)
	store, key := f.d.ledgerStore(), ledgerKeyAt(t, f.r, f.surface.sessions["worker"].Cwd)
	// The ledger keeps whole seconds; a second per write gives every submit its own time.
	at := time.Now().Add(-time.Minute)
	write := func(req ledger.WorkRequest) ledger.WorkResult {
		t.Helper()
		req.ProjectKey = key
		at = at.Add(time.Second)
		result, err := store.Work(req, at)
		if err != nil {
			t.Fatal(err)
		}
		return result
	}
	goal := write(ledger.WorkRequest{SessionID: "lead", Action: ledger.WorkAdd, Text: "Imports run in the window you pick", Fields: ledger.WorkFields{Type: ledger.WorkFeature}}).Item.ID
	write(ledger.WorkRequest{SessionID: "lead", Action: ledger.WorkClaim, ItemID: goal})
	sections := map[string]string{}
	for _, name := range []string{"problem", "prior-art", "current-behavior", "before-after", "preserve", "examples", "splitting-example", "alternatives", "authority"} {
		sections[name] = name + " written"
	}
	write(ledger.WorkRequest{SessionID: "lead", Action: ledger.WorkScope, ItemID: goal, Scope: &ledger.ScopeWrite{Sections: sections, Assumptions: []ledger.Assumption{{Claim: "the window is stored per user", Check: "read the settings table"}}}})
	step := func(parent, text string, typ ledger.WorkType, by string) string {
		id := write(ledger.WorkRequest{SessionID: by, Action: ledger.WorkAdd, Text: text, Fields: ledger.WorkFields{Parent: parent, Type: typ}}).Item.ID
		write(ledger.WorkRequest{SessionID: by, Action: ledger.WorkClaim, ItemID: id})
		return id
	}
	window := step(goal, "store the window", "", "worker")
	restart := step(goal, "The window survives a restart", ledger.WorkFeature, "lead")
	reload := step(restart, "reload the window on start", "", "worker")
	steps := []string{window, reload, restart}
	for _, id := range []string{window, reload} {
		write(ledger.WorkRequest{SessionID: "worker", Action: ledger.WorkSubmit, ItemID: id})
	}
	write(ledger.WorkRequest{SessionID: "lead", Action: ledger.WorkSubmit, ItemID: restart})
	write(ledger.WorkRequest{SessionID: "lead", Action: ledger.WorkSubmit, ItemID: goal})

	batch, ok := batchOn(f.sweepReviews(t))
	if !ok || !slices.Equal(reviewed(batch), []string{goal}) || !batch.Reviews[0].Feature || batch.Reason != "1 to review" {
		t.Fatalf("the person's batch = %+v", batch)
	}
	if got := reviewed(decisionItem{Reviews: batch.Reviews[0].Items}); !slices.Equal(got, steps) {
		t.Fatalf("the feature's items = %v, want %v", got, steps)
	}

	person := principal{ID: localDashboardPrincipal, Kind: principalPerson}
	if reply := f.review(t, person, key, reviewReject, "it ignores the time zone", reload); reply.Status != http.StatusOK {
		t.Fatalf("sending back one item of the feature answered %d %s", reply.Status, reply.Body)
	}
	if reply := f.review(t, person, key, reviewApprove, "", goal); reply.Status != http.StatusConflict || !strings.Contains(string(reply.Body), "still has work under way: "+reload+" in_progress") {
		t.Fatalf("approving a feature with an item sent back answered %d %s", reply.Status, reply.Body)
	}
	write(ledger.WorkRequest{SessionID: "worker", Action: ledger.WorkSubmit, ItemID: reload})
	if reply := f.review(t, person, key, reviewApprove, "", goal); reply.Status != http.StatusOK {
		t.Fatalf("approving the feature answered %d %s", reply.Status, reply.Body)
	}
	for _, id := range append(steps, goal) {
		if item := f.workItem(t, key, id); item.State != ledger.WorkDone || item.Reviewer != surface.PersonSessionID {
			t.Fatalf("%s after the person approved its feature = %+v", id, item)
		}
	}
}

func TestAReviewOfASubmitThePersonReadIsRefusedOnceTheItemWasSubmittedAgain(t *testing.T) {
	f := newMCPAnswerFixture(t)
	key, id := f.submitWork(t, "Import the March export")
	batch, ok := batchOn(f.sweepReviews(t))
	if !ok || len(batch.Reviews) != 1 || batch.Reviews[0].Submit != 1 {
		t.Fatalf("the person's batch = %+v", batch)
	}
	read := map[string]int{id: batch.Reviews[0].Submit}

	store := f.d.ledgerStore()
	for _, step := range []ledger.WorkRequest{{SessionID: "lead", Action: ledger.WorkReject, Reason: "the totals are off"}, {SessionID: "worker", Action: ledger.WorkSubmit}} {
		step.ProjectKey, step.ItemID = key, id
		if _, err := store.Work(step, time.Now()); err != nil {
			t.Fatal(err)
		}
	}
	person := principal{ID: localDashboardPrincipal, Kind: principalPerson}
	approve := dashboardActionRequest{Action: workReviewAction, LedgerKey: key, WorkItems: []string{id}, Verdict: reviewApprove, Submits: read}
	if reply := f.d.doAction(t.Context(), person, approve); reply.Status != http.StatusConflict || !strings.Contains(string(reply.Body), `"moved_on"`) || !strings.Contains(string(reply.Body), "submitted again since submit 1") {
		t.Fatalf("approving an older submit answered %d %s", reply.Status, reply.Body)
	}
	if out, refused := callMCP(t, f.lead, "agenthail_ledger_write", map[string]any{"op": "work", "clientRequestId": "stale-approve", "request": map[string]any{"action": "approve", "itemId": id, "submits": read}}); !refused || !strings.Contains(fmt.Sprint(out), "submitted again since submit 1") {
		t.Fatalf("an MCP approval of an older submit = %v", out)
	}
	if item := f.workItem(t, key, id); item.State != ledger.WorkInReview || item.Submit != 2 {
		t.Fatalf("after refused approvals of an older submit the item reads %+v", item)
	}

	batch, _ = batchOn(f.sweepReviews(t))
	approve.Submits = map[string]int{id: batch.Reviews[0].Submit}
	if reply := f.d.doAction(t.Context(), person, approve); reply.Status != http.StatusOK || f.workItem(t, key, id).State != ledger.WorkDone {
		t.Fatalf("approving the submit the person read answered %d %s", reply.Status, reply.Body)
	}
}

func TestAReviewNoticeThatCannotBeSentIsLoggedOnceNotOnEverySweep(t *testing.T) {
	f := newMCPAnswerFixture(t)
	store, key := f.d.ledgerStore(), ledgerKeyAt(t, f.r, f.surface.sessions["worker"].Cwd)
	added, err := store.Work(ledger.WorkRequest{ProjectKey: key, SessionID: "worker", Action: ledger.WorkAdd, Text: "Import the March export"}, time.Now())
	if err != nil {
		t.Fatal(err)
	}
	for _, action := range []ledger.WorkAction{ledger.WorkClaim, ledger.WorkSubmit} {
		if _, err := store.Work(ledger.WorkRequest{ProjectKey: key, SessionID: "gone", Action: action, ItemID: added.Item.ID}, time.Now()); err != nil {
			t.Fatal(err)
		}
	}
	logged := captureLog(f.d)
	for range 3 {
		f.sweepReviews(t)
	}
	if failures := strings.Count(logged.String(), "reviews: ask "); failures != 1 {
		t.Fatalf("a brief request that cannot reach its holder was logged %d times over three sweeps:\n%s", failures, logged)
	}
}

func ledgerNotices(t *testing.T, d *Daemon, sessionID string) []string {
	t.Helper()
	rows, err := d.Registry.ListQueue(true, d.adapters())
	if err != nil {
		t.Fatal(err)
	}
	var notices []string
	for _, row := range rows {
		if row.SessionID == sessionID && strings.HasPrefix(row.Message, "[intent ledger]") {
			notices = append(notices, row.Message)
		}
	}
	return notices
}

func (f *mcpAnswerFixture) leadHoldsInReview(t *testing.T, text string, at time.Time) string {
	t.Helper()
	store, key := f.d.ledgerStore(), ledgerKeyAt(t, f.r, f.surface.sessions["lead"].Cwd)
	added, err := store.Work(ledger.WorkRequest{ProjectKey: key, SessionID: "lead", Action: ledger.WorkAdd, Text: text}, at)
	if err != nil {
		t.Fatal(err)
	}
	for _, action := range []ledger.WorkAction{ledger.WorkClaim, ledger.WorkSubmit} {
		if _, err := store.Work(ledger.WorkRequest{ProjectKey: key, SessionID: "lead", Action: action, ItemID: added.Item.ID}, at); err != nil {
			t.Fatal(err)
		}
	}
	return added.Item.ID
}

func TestABacklogOfFiftyOverdueReviewNoticesReachesTheLeadAsOneTurnAndANewReviewStillOnItsOwn(t *testing.T) {
	f := newMCPAnswerFixture(t)
	f.asProjectLead(t, "lead")
	hold := func(text string, at time.Time) string { return f.leadHoldsInReview(t, text, at) }
	overdue := time.Now().Add(-time.Hour)
	var backlog []string
	for i := range 50 {
		backlog = append(backlog, hold(fmt.Sprintf("Import export %d", i), overdue))
	}

	f.sweepReviews(t)
	notices := ledgerNotices(t, f.d, "lead")
	if len(notices) != 1 || !strings.Contains(notices[0], "50 review notices") {
		t.Fatalf("a backlog of 50 reached the lead as %d notices: %q", len(notices), notices)
	}
	for _, id := range backlog {
		if !strings.Contains(notices[0]+"\n", "\n- "+id+"\n") {
			t.Fatalf("the digest leaves out %s: %s", id, notices[0])
		}
	}
	f.sweepReviews(t)
	if again := ledgerNotices(t, f.d, "lead"); len(again) != 1 {
		t.Fatalf("the next sweep told the lead again: %q", again[1:])
	}

	late := hold("Import the May export", overdue)
	f.sweepReviews(t)
	notices = ledgerNotices(t, f.d, "lead")
	if len(notices) != 2 || !strings.Contains(notices[1], "You hold "+ledger.ShortID(late)+" and it is in review") {
		t.Fatalf("an overdue review after the digest was not told on its own, without the 50 again: %q", notices[1:])
	}

	fresh := hold("Import the June export", time.Now())
	f.sweepReviews(t)
	notices = ledgerNotices(t, f.d, "lead")
	if len(notices) != 3 || !strings.Contains(notices[2], "You hold "+ledger.ShortID(fresh)+" and it is in review") {
		t.Fatalf("a review that just started was not told on its own: %q", notices[1:])
	}
}

func TestABacklogForAnArchivedLeadWaitsForTheLeadInsteadOfCountingAsTold(t *testing.T) {
	f := newMCPAnswerFixture(t)
	f.asProjectLead(t, "lead")
	overdue := time.Now().Add(-time.Hour)
	first, second := f.leadHoldsInReview(t, "Import the March export", overdue), f.leadHoldsInReview(t, "Import the April export", overdue)
	if err := f.r.ArchiveSession("lead", time.Now()); err != nil {
		t.Fatal(err)
	}
	f.sweepReviews(t)
	if notices := ledgerNotices(t, f.d, "lead"); len(notices) != 0 {
		t.Fatalf("an archived lead was told: %q", notices)
	}

	if _, err := f.r.UnarchiveSession("lead"); err != nil {
		t.Fatal(err)
	}
	f.sweepReviews(t)
	notices := ledgerNotices(t, f.d, "lead")
	if len(notices) != 1 || !strings.Contains(notices[0], "\n- "+first) || !strings.Contains(notices[0], "\n- "+second) {
		t.Fatalf("the lead back from the archive was not told of the reviews that waited for it: %q", notices)
	}
}
