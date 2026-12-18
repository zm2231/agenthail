package daemon

import (
	"cmp"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/projectresolve"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

const (
	workReviewAction = "work-review"
	workReviewEvent  = "work.review"
	reviewApprove    = "approve"
	reviewReject     = "reject"
)

type reviewView struct {
	WorkItem    string              `json:"workItem"`
	Title       string              `json:"title"`
	Holder      string              `json:"holder,omitempty"`
	HolderAlias string              `json:"holderAlias,omitempty"`
	HolderName  string              `json:"holderName,omitempty"`
	Since       time.Time           `json:"since,omitzero"`
	Submit      int                 `json:"submit,omitempty"`
	Asked       string              `json:"asked,omitempty"`
	Brief       *ledger.Brief       `json:"brief"`
	Passed      string              `json:"passed,omitempty"`
	Parent      string              `json:"parent,omitempty"`
	Phase       ledger.Phase        `json:"phase,omitempty"`
	Proof       *ledger.ProofCounts `json:"proof,omitempty"`
	PRs         []ledgerPagePR      `json:"prs,omitempty"`
	Feature     bool                `json:"feature,omitempty"`
	Items       []reviewView        `json:"items,omitempty"`
}

type reviewQueue struct {
	batches   []decisionItem
	held      []leadHandledItem
	selfHeld  []leadHandledItem
	forPerson []leadHandledItem
	briefless []briefRequest
}

type briefRequest struct {
	key, item, title, holder string
	since                    time.Time
}

const askedShownRunes = 600

func (d *Daemon) reviewQueue(rows []dashboardSession) reviewQueue {
	store := d.ledgerStore()
	keys, err := store.ProjectKeys()
	if err != nil {
		d.log.Printf("reviews: ledger projects: %s", err)
		return reviewQueue{}
	}
	var (
		queue    reviewQueue
		projects map[string]reviewProject
		prs      map[string]registry.SessionPR
	)
	for _, key := range keys {
		if owner, err := store.RemoteOwner(key); err != nil || owner != "" {
			continue
		}
		board, err := store.Board(key)
		if err != nil {
			continue
		}
		var batch []reviewView
		works := board.WorkItems()
		byID := make(map[string]ledger.WorkItem, len(works))
		for _, work := range works {
			byID[work.ID] = work
		}
		items := map[string][]reviewView{}
		for _, work := range works {
			if work.State != ledger.WorkInReview {
				continue
			}
			if projects == nil {
				projects, prs = d.reviewProjects(rows), d.linkedPRs()
			}
			project := projects[key]
			toPerson := func(work ledger.WorkItem) bool { return project.lead == "" || work.ReviewPass != nil }
			holder := ""
			if work.Assignee != "" {
				holder = d.publicSessionID(work.Assignee)
			}
			since := work.InReviewSince()
			if work.Brief == nil && holder != "" && (work.ClauseID != "" || project.lead == "" || work.ReviewPass != nil) {
				queue.briefless = append(queue.briefless, briefRequest{key: key, item: work.ID, title: work.Text, holder: holder, since: since})
			}
			view := func() reviewView {
				counts := work.ProofCounts()
				var brief *ledger.Brief
				if work.Brief != nil {
					written := *work.Brief
					written.By = d.publicSessionID(written.By)
					brief = &written
				}
				view := reviewView{WorkItem: work.ID, Title: work.Text, Holder: holder, Since: since, Submit: work.Submit, Asked: askedWords(board, work), Brief: brief, Parent: work.Parent, Phase: work.Phase, Proof: &counts, PRs: itemPRs(work, prs), Feature: work.Type == ledger.WorkFeature}
				if work.ReviewPass != nil {
					view.Passed = work.ReviewPass.Reason
				}
				return view
			}
			top := ""
			for parent, ok := byID[work.Parent]; ok && parent.Type == ledger.WorkFeature && parent.State == ledger.WorkInReview && toPerson(parent) && parent.ID != top; parent, ok = byID[parent.Parent] {
				top = parent.ID
			}
			if top != "" {
				items[top] = append(items[top], view())
				continue
			}
			if !toPerson(work) {
				held := leadHandledItem{SessionID: holder, ProjectID: project.id, HeldBy: project.lead, Role: "lead", Reason: work.Text, Since: since, WorkItem: work.ID, LedgerKey: key}
				if work.ClauseID != "" {
					held.Reason = work.Text + " (the person asked for it; the lead approves it for them with live evidence)"
					queue.forPerson = append(queue.forPerson, held)
				}
				if holder == project.lead {
					held.Reason = work.Text + " (the lead holds it; a reviewer session it starts approves it)"
					queue.selfHeld = append(queue.selfHeld, held)
				}
				queue.held = append(queue.held, held)
				continue
			}
			batch = append(batch, view())
		}
		if len(batch) == 0 {
			continue
		}
		oldestFirst := func(a, b reviewView) int {
			return cmp.Or(a.Since.Compare(b.Since), cmp.Compare(len(a.WorkItem), len(b.WorkItem)), strings.Compare(a.WorkItem, b.WorkItem))
		}
		for i := range batch {
			if under := items[batch[i].WorkItem]; len(under) > 0 {
				slices.SortFunc(under, oldestFirst)
				batch[i].Items = under
			}
		}
		slices.SortFunc(batch, oldestFirst)
		queue.batches = append(queue.batches, decisionItem{Key: "review:" + key, Group: decisionReview, Kind: decisionReview, ProjectID: projects[key].id, ProjectName: projects[key].name, LedgerKey: key, Reason: fmt.Sprintf("%d to review", len(batch)), Since: batch[0].Since, Reviews: batch})
	}
	return queue
}

func askedWords(board *ledger.Board, work ledger.WorkItem) string {
	clause, ok := board.Clause(work.ClauseID)
	if !ok {
		return ""
	}
	for _, id := range clause.Sources {
		if said, ok := board.Utterance(id); ok && strings.TrimSpace(said.Text) != "" {
			return clipRunes(strings.TrimSpace(said.Text), askedShownRunes)
		}
	}
	return clause.Text
}

type reviewProject struct {
	id   string
	name string
	lead string
}

func (d *Daemon) reviewProjects(rows []dashboardSession) map[string]reviewProject {
	directory, err := d.loadLeadDirectory()
	leads := err == nil
	if !leads {
		d.log.Printf("reviews: read the leads: %s", err)
	}
	projects, seen := map[string]reviewProject{}, map[string]bool{}
	for _, row := range rows {
		if row.Project == nil || seen[row.Project.ID] {
			continue
		}
		seen[row.Project.ID] = true
		key, err := projectresolve.LedgerKey(d.Registry, row.Project)
		if err != nil || key == "" {
			continue
		}
		project := projects[key]
		if project.id == "" {
			project.id, project.name = row.Project.ID, row.Project.DisplayName
		}
		if leads {
			if lead, ok := directory.leadOf(row.Project); ok {
				project.lead = d.publicSessionID(lead.sessionID)
			}
		}
		projects[key] = project
	}
	specs, err := d.Registry.Coordinators()
	if err != nil {
		d.log.Printf("reviews: read the coordinators: %s", err)
		return projects
	}
	service := d.coordinator()
	for _, spec := range specs {
		if !d.hearingLead(spec) {
			continue
		}
		found := projectresolve.CoordinatorCatalogProject(spec)
		key, err := projectresolve.LedgerKey(d.Registry, found)
		if err != nil || key == "" || projects[key].lead != "" {
			continue
		}
		project := projects[key]
		if project.id == "" {
			project.id, project.name = found.ID, found.DisplayName
		}
		project.lead = d.publicSessionID(service.LeadSession(spec))
		projects[key] = project
	}
	return projects
}

// The ledger does not know who leads a project, so this host checks a review-pass, and a write marked asLead, against its coordinator records before the write is recorded here or sent to the ledger's owner, and marks an asLead write by the lead itself byLead.
func (d *Daemon) stampLeadWrite(path string, body []byte) ([]byte, error) {
	if path == "/api/v1/ledger/question" {
		var req ledger.QuestionRequest
		if json.Unmarshal(body, &req) == nil && req.AsLead && !d.leadsLedger(req.SessionID, req.ProjectKey) {
			return nil, fmt.Errorf("only the lead of the project whose ledger is %s decides its routine questions", req.ProjectKey)
		}
		return body, nil
	}
	if path != "/api/v1/ledger/work" {
		return body, nil
	}
	var fields map[string]json.RawMessage
	var req ledger.WorkRequest
	if json.Unmarshal(body, &fields) != nil || json.Unmarshal(body, &req) != nil {
		return body, nil
	}
	byLead := false
	if req.Action == ledger.WorkReviewPass || req.AsLead {
		switch {
		case d.leadsLedger(req.SessionID, req.ProjectKey):
			byLead = req.AsLead
		case req.Action == ledger.WorkReviewPass:
			return nil, fmt.Errorf("only the lead of the project whose ledger is %s passes a review on to the person; other sessions review with approve or reject", req.ProjectKey)
		default:
			if starter, err := d.Registry.AgentStarter(req.SessionID); err != nil || starter == "" || !d.leadsLedger(starter, req.ProjectKey) {
				return nil, fmt.Errorf("only the lead of the project whose ledger is %s, or a session it started, writes asLead", req.ProjectKey)
			}
		}
	}
	if _, carried := fields["byLead"]; !carried && !byLead {
		return body, nil
	}
	delete(fields, "byLead")
	if byLead {
		fields["byLead"] = json.RawMessage("true")
	}
	return json.Marshal(fields)
}

func (d *Daemon) leadsLedger(sessionID, key string) bool {
	session, err := d.Registry.Session(sessionID)
	if err != nil || session == nil {
		return false
	}
	project, err := d.sessionProject(*session)
	if err != nil || project == nil {
		return false
	}
	directory, err := d.loadLeadDirectory()
	if err != nil {
		return false
	}
	if lead, ok := directory.leadOf(project); !ok || lead.sessionID != session.ID {
		return false
	}
	own, err := projectresolve.LedgerKey(d.Registry, project)
	return err == nil && own == key
}

func (d *Daemon) anyReviewHere() bool {
	store := d.ledgerStore()
	keys, err := store.ProjectKeys()
	if err != nil {
		return false
	}
	for _, key := range keys {
		if owner, err := store.RemoteOwner(key); err != nil || owner != "" {
			continue
		}
		if board, err := store.Board(key); err == nil && slices.ContainsFunc(board.WorkItems(), func(item ledger.WorkItem) bool { return item.State == ledger.WorkInReview }) {
			return true
		}
	}
	return false
}

// The person's batch for a project pushes once, when it opens; reviews that join an open batch do not push, and the batch closes once a sweep sees it empty.
func (d *Daemon) sweepReviewPushes(ctx context.Context) {
	open, err := d.Registry.OpenReviewBatches()
	if err != nil {
		d.log.Printf("reviews: read the open batches: %s", err)
		return
	}
	var queue reviewQueue
	if d.anyReviewHere() {
		rows, _, err := d.decisionRows(ctx)
		if err != nil {
			d.log.Printf("reviews: read the sessions: %s", err)
			return
		}
		queue = d.reviewQueue(rows)
	}
	for _, batch := range queue.batches {
		open = slices.DeleteFunc(open, func(key string) bool { return key == batch.LedgerKey })
		d.pushBatch(batch)
	}
	for _, key := range open {
		if err := d.Registry.CloseReviewBatch(key); err != nil {
			d.log.Printf("reviews: close the batch of %s: %s", key, err)
		}
	}
	var notices []reviewNotice
	for _, request := range queue.briefless {
		notices = append(notices, briefNotice(request))
	}
	for _, held := range queue.selfHeld {
		notices = append(notices, selfHeldNotice(held))
	}
	for _, held := range queue.forPerson {
		notices = append(notices, leadAskedNotice(held))
	}
	d.sendReviewNotices(notices, time.Now())
	d.reviewNoticeFailures.endSweep()
}

// reviewNoticeBacklog is how long after an item enters review its notice
// counts as backlog. A deliverable notice goes out on the first sweep, so an
// unsent one this old has been failing, the daemon was down, or the notice
// only now has someone to go to, such as a newly appointed lead. Each of
// those can be many notices at once, so they go together.
const reviewNoticeBacklog = 2 * askSweepEvery

type reviewNotice struct {
	to      noticeRecipient
	key     string
	item    string
	kind    reviewNoticeKind
	since   time.Time
	message string
	failed  string
}

type reviewNoticeKind int

const (
	reviewNoticeBrief reviewNoticeKind = iota
	reviewNoticeSelfHeld
	reviewNoticeAsked
)

// sendReviewNotices sends each notice on its own, except that a recipient's
// backlog goes out as one digest when it holds several notices, so it
// arrives as one turn rather than a turn for each item.
func (d *Daemon) sendReviewNotices(notices []reviewNotice, now time.Time) {
	var (
		recipients []string
		overdue    = map[string][]reviewNotice{}
	)
	for _, notice := range notices {
		if now.Sub(notice.since) < reviewNoticeBacklog {
			d.sendReviewNotice(notice)
			continue
		}
		used, err := d.Registry.DeliveryKeyUsed(notice.key)
		if err != nil {
			if d.reviewNoticeFailures.first(notice.key) {
				d.log.Printf("reviews: "+notice.failed+": %s", d.resolveDisplay(notice.to.sessionID), err)
			}
			continue
		}
		if used {
			continue
		}
		if _, seen := overdue[notice.to.sessionID]; !seen {
			recipients = append(recipients, notice.to.sessionID)
		}
		overdue[notice.to.sessionID] = append(overdue[notice.to.sessionID], notice)
	}
	for _, recipient := range recipients {
		if backlog := overdue[recipient]; len(backlog) == 1 {
			d.sendReviewNotice(backlog[0])
		} else {
			d.sendReviewDigest(backlog)
		}
	}
}

func (d *Daemon) sendReviewNotice(notice reviewNotice) {
	if _, err := d.sendNotice(notice.to, notice.message, notice.key); err != nil && d.reviewNoticeFailures.first(notice.key) {
		d.log.Printf("reviews: "+notice.failed+": %s", d.resolveDisplay(notice.to.sessionID), err)
	}
}

func (d *Daemon) sendReviewDigest(backlog []reviewNotice) {
	keys := make([]string, len(backlog))
	since := backlog[0].since
	byKind := map[reviewNoticeKind][]string{}
	for i, notice := range backlog {
		keys[i] = notice.key
		if notice.since.Before(since) {
			since = notice.since
		}
		byKind[notice.kind] = append(byKind[notice.kind], notice.item)
	}
	slices.Sort(keys)
	sum := sha256.Sum256([]byte(backlog[0].to.sessionID + "\x00" + strings.Join(keys, "\x00")))
	key := "review-digest:" + hex.EncodeToString(sum[:12])
	recipient := backlog[0].to.sessionID
	if _, err := d.sendNotice(backlog[0].to, reviewDigest(len(backlog), since, byKind), key); err != nil {
		if d.reviewNoticeFailures.first("review-digest:" + recipient) {
			d.log.Printf("reviews: tell %s about %d review notices at once: %s", d.resolveDisplay(recipient), len(backlog), err)
		}
		return
	}
	if queued, err := d.Registry.DeliveryKeyUsed(key); err != nil || !queued {
		return
	}
	if err := d.Registry.CoverDeliveryKeys(key, keys, time.Now()); err != nil && d.reviewNoticeFailures.first("review-cover:"+recipient) {
		d.log.Printf("reviews: record the %d review notices %s carried: %s", len(keys), key, err)
	}
}

func reviewDigest(count int, since time.Time, byKind map[reviewNoticeKind][]string) string {
	lines := []string{fmt.Sprintf("[intent ledger] %d review notices are for you, the oldest from %s.\nThey come together here rather than as a turn each.", count, since.Format("2006-01-02 15:04 MST"))}
	for _, kind := range []reviewNoticeKind{reviewNoticeSelfHeld, reviewNoticeAsked, reviewNoticeBrief} {
		items := byKind[kind]
		if len(items) == 0 {
			continue
		}
		switch kind {
		case reviewNoticeSelfHeld:
			lines = append(lines, "", "You hold these and they are in review, and they do not go to the person. As the project's lead, check each and approve or reject it with --as-lead, or start a reviewer session to check it.")
		case reviewNoticeAsked:
			lines = append(lines, "", "Work the person asked for, in review and yours to approve for them, not theirs. Approve each with agenthail ledger work approve <item> --as-lead once it has a brief that says what was checked live and how, and a passing proof step from a live check this round. Pass one on with review-pass only for what you can't do: their hands, their device, or a product call, with the reason.")
		case reviewNoticeBrief:
			lines = append(lines, "", "In review without a brief. The person reads it first, and work they asked for is approved for them only with one. Write each in plain words: agenthail ledger work brief <item> --changed \"...\" --see \"...\" --checked \"...\".")
		}
		for _, item := range items {
			lines = append(lines, "- "+item)
		}
	}
	return strings.Join(lines, "\n")
}

// sweepFailures logs a failure that repeats every sweep only on the first
// sweep it fails, and again once it has stopped failing and fails anew.
type sweepFailures struct {
	mu      sync.Mutex
	logged  map[string]bool
	current map[string]bool
}

func (f *sweepFailures) first(key string) bool {
	f.mu.Lock()
	defer f.mu.Unlock()
	if f.current == nil {
		f.current = map[string]bool{}
	}
	f.current[key] = true
	return !f.logged[key]
}

func (f *sweepFailures) endSweep() {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.logged, f.current = f.current, nil
}

func (d *Daemon) pushBatch(batch decisionItem) {
	opened, err := d.Registry.OpenReviewBatch(batch.LedgerKey, time.Now())
	if err != nil {
		d.log.Printf("reviews: open the batch of %s: %s", batch.LedgerKey, err)
		return
	}
	if !opened {
		return
	}
	first := batch.Reviews[0]
	message := shownLine(first.Title, headlineShownRunes) + " is ready for your review"
	if len(batch.Reviews) > 1 {
		message = fmt.Sprintf("%d items are ready for your review", len(batch.Reviews))
		if batch.ProjectName != "" {
			message = fmt.Sprintf("%d items in %s are ready for your review", len(batch.Reviews), batch.ProjectName)
		}
	}
	hostID := d.hostIdentity().ID
	mobile := mobileNotification{Title: "Review", Message: message, SessionID: first.Holder, EventType: workReviewEvent, CollapseID: reviewPushKey(hostID, batch.LedgerKey),
		DedupeKey: reviewPushKey(hostID, batch.LedgerKey, strconv.FormatInt(batch.Since.UnixMilli(), 10))}
	d.sendTurnNeedsYou(first.Holder, mobile.Title, message, mobile)
}

func briefNotice(request briefRequest) reviewNotice {
	return reviewNotice{
		to:      noticeRecipient{sessionID: request.holder, role: "holder"},
		key:     fmt.Sprintf("review-brief:%s:%s:%d", request.key, request.item, request.since.UnixMilli()),
		item:    request.item,
		kind:    reviewNoticeBrief,
		since:   request.since,
		message: fmt.Sprintf("[intent ledger] %s (%q) is in review without a brief.\nThe person reads it first, and work they asked for is approved for them only with one. Write it in plain words for them: what changed for them, how they see it themselves, and what was checked live and how.\nagenthail ledger work brief %s --changed \"...\" --see \"...\" --checked \"...\"", ledger.ShortID(request.item), request.title, request.item),
		failed:  "ask %s for a brief on " + request.item,
	}
}

const approveForThePerson = "Approve it for the person with agenthail ledger work approve %s --as-lead once it has a brief that says what was checked live and how, and a passing proof step from a live check this round. Pass it to them with review-pass only for what you can't do: their hands, their device, or a product call, with the reason."

func leadAskedNotice(held leadHandledItem) reviewNotice {
	return reviewNotice{
		to:      noticeRecipient{sessionID: held.HeldBy, role: "lead"},
		key:     fmt.Sprintf("review-asked:%s:%s:%d", held.LedgerKey, held.WorkItem, held.Since.UnixMilli()),
		item:    held.WorkItem,
		kind:    reviewNoticeAsked,
		since:   held.Since,
		message: fmt.Sprintf("[intent ledger] %s, work the person asked for, is in review and comes to you, not to them.\n"+approveForThePerson, ledger.ShortID(held.WorkItem), held.WorkItem),
		failed:  "tell %s about " + held.WorkItem,
	}
}

func selfHeldNotice(held leadHandledItem) reviewNotice {
	return reviewNotice{
		to:      noticeRecipient{sessionID: held.HeldBy, role: "lead"},
		key:     fmt.Sprintf("review-self:%s:%s:%d", held.LedgerKey, held.WorkItem, held.Since.UnixMilli()),
		item:    held.WorkItem,
		kind:    reviewNoticeSelfHeld,
		since:   held.Since,
		message: fmt.Sprintf("[intent ledger] You hold %s and it is in review, and it does not go to the person.\nAs the project's lead, check it and approve or reject it with --as-lead, or start a reviewer session to check it.\nIts id is %s.", ledger.ShortID(held.WorkItem), held.WorkItem),
		failed:  "tell %s it holds " + held.WorkItem,
	}
}

func reviewPushKey(parts ...string) string {
	sum := sha256.Sum256([]byte(strings.Join(parts, "\x00")))
	return "review-" + hex.EncodeToString(sum[:16])
}

// The singular workItem is the same as a one-item workItems, for phone apps that update after the daemon does.
func reviewedItems(request dashboardActionRequest) []string {
	var ids []string
	for _, id := range append(slices.Clone(request.WorkItems), request.WorkItem) {
		if id = strings.TrimSpace(id); id != "" && !slices.Contains(ids, id) {
			ids = append(ids, id)
		}
	}
	return ids
}

func (d *Daemon) doWorkReview(ctx context.Context, p principal, request dashboardActionRequest) (actionResult, error) {
	if !p.forThePerson() {
		return actionResult{}, actionFailed(http.StatusForbidden, "forbidden", "only the person reviews through work-review; a session approves or sends back with the ledger's approve and reject")
	}
	key, ids, verdict, note := strings.TrimSpace(request.LedgerKey), reviewedItems(request), request.Verdict, strings.TrimSpace(request.Note)
	switch {
	case key == "" || len(ids) == 0:
		return actionResult{}, invalidRequest("work-review needs ledgerKey and workItems")
	case verdict != reviewApprove && verdict != reviewReject:
		return actionResult{}, invalidRequest("work-review verdict is approve or reject")
	case verdict == reviewReject && note == "":
		return actionResult{}, invalidRequest("sending work back needs a note: what it still needs")
	case verdict == reviewReject && len(ids) > 1:
		return actionResult{}, invalidRequest("send back one item at a time, each with what it still needs")
	}
	store := d.ledgerStore()
	if owner, err := store.RemoteOwner(key); err != nil || owner != "" {
		return actionResult{}, staleRequest()
	}
	board, err := store.Board(key)
	if err != nil {
		return actionResult{}, staleRequest()
	}
	action := ledger.WorkApprove
	if verdict == reviewReject {
		action = ledger.WorkReject
	}
	if err := movedOn(board, action, request.Submits, ids); err != nil {
		return actionResult{}, err
	}
	yours, err := d.personReviewItems(ctx, key)
	if err != nil {
		return actionResult{}, err
	}
	var (
		holders  []string
		byHolder = map[string][]ledger.WorkItem{}
	)
	for _, id := range ids {
		work, found := board.WorkItem(id)
		if !found || work.State != ledger.WorkInReview || work.Assignee == "" || !yours[work.ID] {
			return actionResult{}, staleRequest()
		}
		if _, seen := byHolder[work.Assignee]; !seen {
			holders = append(holders, work.Assignee)
		}
		byHolder[work.Assignee] = append(byHolder[work.Assignee], work)
	}
	words, outcome := "Approved.", "approved"
	if verdict == reviewReject {
		words, outcome = "Sent back.", "sent back"
	}
	if note != "" {
		words += " " + note
	}
	var (
		done []string
		refs []string
	)
	for _, holder := range holders {
		works := byHolder[holder]
		itemIDs := make([]string, len(works))
		stamp := words
		for i, work := range works {
			itemIDs[i] = work.ID
			stamp += fmt.Sprintf("\x00%s@%d", work.ID, work.InReviewSince().UnixMilli())
			for _, id := range board.InReviewUnder(work.ID) {
				if child, ok := board.WorkItem(id); ok {
					stamp += fmt.Sprintf("\x00%s@%d", child.ID, child.InReviewSince().UnixMilli())
				}
			}
		}
		sum := sha256.Sum256([]byte(stamp))
		ref := fmt.Sprintf("work-review:%s:%s", key, hex.EncodeToString(sum[:12]))
		said := words
		if len(works) > 1 {
			said = fmt.Sprintf("%s (%s)", words, strings.Join(itemIDs, ", "))
		}
		utterance := ledger.Utterance{ProjectKey: key, Ref: ref, SpeakerID: surface.PersonSessionID, TargetID: holder, Text: said, At: time.Now(), CapturedBy: ledger.CapturedByAsk}
		if session, err := d.Registry.Session(holder); err == nil && session != nil {
			utterance.Surface = string(session.Surface)
		}
		if _, _, err := store.RecordUtterance(utterance); err != nil {
			return actionResult{}, actionFailed(http.StatusConflict, "conflict", err.Error())
		}
		req := ledger.WorkRequest{ProjectKey: key, SessionID: holder, Action: action, ItemIDs: itemIDs, Reason: note, UtteranceID: ref, Submits: request.Submits}
		if action == ledger.WorkReject {
			req.ItemIDs, req.ItemID = nil, itemIDs[0]
		}
		if _, err := store.Work(req, time.Now()); err != nil {
			applied := append(done, d.reviewedNow(key, itemIDs, verdict)...)
			if len(applied) > 0 {
				d.decisions.poke()
				return actionResult{}, actionFailed(http.StatusConflict, "refused", fmt.Sprintf("%s %s; the rest were not: %s", outcome, strings.Join(applied, ", "), err))
			}
			if now, err := store.Board(key); err == nil {
				if moved := movedOn(now, action, request.Submits, itemIDs); moved != nil {
					return actionResult{}, moved
				}
			}
			var refusal *ledger.Refusal
			if now, _ := board.WorkItem(itemIDs[0]); now.State != ledger.WorkInReview || !errors.As(err, &refusal) {
				return actionResult{}, staleRequest()
			}
			return actionResult{}, actionFailed(http.StatusConflict, "refused", err.Error())
		}
		done, refs = append(done, itemIDs...), append(refs, ref)
		message := fmt.Sprintf("[intent ledger] The person %s %s.", outcome, reviewedTitles(works))
		if note != "" {
			message += " " + note
		}
		if _, err := d.sendNotice(noticeRecipient{sessionID: holder, role: "holder"}, message, ref); err != nil {
			d.log.Printf("reviews: tell %s about %s: %s", d.resolveDisplay(holder), strings.Join(itemIDs, ", "), err)
		}
	}
	d.decisions.poke()
	result := map[string]any{"outcome": outcome, "workItems": done, "utteranceIds": refs}
	if len(done) == 1 {
		result["workItem"], result["utteranceId"] = done[0], refs[0]
	}
	return actionOK(map[string]any{"ok": true, "result": result}), nil
}

func movedOn(board *ledger.Board, action ledger.WorkAction, submits map[string]int, ids []string) error {
	err := board.MovedSince(action, submits, ids)
	var refusal *ledger.Refusal
	if !errors.As(err, &refusal) {
		return err
	}
	return actionFailed(http.StatusConflict, "moved_on", refusal.Reason)
}

// The person decides only what their review queue lists, so the action reads the same queue the decisions page shows.
func (d *Daemon) personReviewItems(ctx context.Context, key string) (map[string]bool, error) {
	rows, _, err := d.decisionRows(ctx)
	if err != nil {
		return nil, err
	}
	yours := map[string]bool{}
	for _, batch := range d.reviewQueue(rows).batches {
		if batch.LedgerKey != key {
			continue
		}
		for _, review := range batch.Reviews {
			yours[review.WorkItem] = true
			for _, item := range review.Items {
				yours[item.WorkItem] = true
			}
		}
	}
	return yours, nil
}

func (d *Daemon) reviewedNow(key string, itemIDs []string, verdict string) []string {
	board, err := d.ledgerStore().Board(key)
	if err != nil {
		return nil
	}
	want := ledger.WorkDone
	if verdict == reviewReject {
		want = ledger.WorkInProgress
	}
	var applied []string
	for _, id := range itemIDs {
		if work, ok := board.WorkItem(id); ok && work.State == want && work.Reviewer == surface.PersonSessionID {
			applied = append(applied, id)
		}
	}
	return applied
}

func reviewedTitles(works []ledger.WorkItem) string {
	named := make([]string, len(works))
	for i, work := range works {
		named[i] = fmt.Sprintf("%s (%q)", work.ID, work.Text)
	}
	return strings.Join(named, ", ")
}

func stampPersonWrite(path string, body []byte, person bool) []byte {
	if path != "/api/v1/ledger/question" {
		return body
	}
	var fields map[string]json.RawMessage
	if json.Unmarshal(body, &fields) != nil {
		return body
	}
	delete(fields, "byPerson")
	if person {
		fields["byPerson"] = json.RawMessage("true")
	}
	out, err := json.Marshal(fields)
	if err != nil {
		return body
	}
	return out
}
