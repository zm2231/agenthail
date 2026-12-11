package daemon

import (
	"bytes"
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"sort"
	"strings"
	"time"

	"github.com/google/uuid"
	"github.com/zm2231/agenthail/internal/dashconfig"
	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/project"
	"github.com/zm2231/agenthail/internal/projectresolve"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/workspace"
)

type catalogViewState struct {
	archive   registry.ArchiveState
	attention map[string]time.Time
	marks     map[string]registry.SessionMark
	reads     map[string]surface.ReadState
	turnEnds  map[string]registry.TurnEnd
	asks      map[string]registry.Ask
	notices   map[string]registry.TurnNotice
	judgments map[string]registry.TurnJudgment
	leads     leadDirectory
	held      map[string][]heldWorkRow
}

func (d *Daemon) buildCatalogViewState() (catalogViewState, error) {
	archive, err := d.Registry.ArchiveState()
	if err != nil {
		return catalogViewState{}, fmt.Errorf("read archive state: %w", err)
	}
	open, err := d.Registry.OpenAsks()
	if err != nil {
		return catalogViewState{}, fmt.Errorf("read open asks: %w", err)
	}
	attention := make(map[string]time.Time, len(open))
	for _, ask := range open {
		if registry.AskWaitsOnPerson(ask) && ask.Origin != registry.AskOriginDelivery && ask.CreatedAt.After(attention[ask.SessionID]) {
			attention[ask.SessionID] = ask.CreatedAt
		}
	}
	marks, err := d.Registry.SessionMarks()
	if err != nil {
		return catalogViewState{}, fmt.Errorf("read pinned and snoozed sessions: %w", err)
	}
	reads, err := d.Registry.CodexReadStates()
	if err != nil {
		return catalogViewState{}, fmt.Errorf("read read states: %w", err)
	}
	turnEnds, err := d.Registry.CurrentTurnEnds()
	if err != nil {
		return catalogViewState{}, fmt.Errorf("read turn ends: %w", err)
	}
	asks, err := d.Registry.RowAsks()
	if err != nil {
		return catalogViewState{}, fmt.Errorf("read asks: %w", err)
	}
	notices, err := d.Registry.TurnNotices()
	if err != nil {
		return catalogViewState{}, fmt.Errorf("read turn notices: %w", err)
	}
	judgments, err := d.Registry.CurrentTurnJudgments()
	if err != nil {
		return catalogViewState{}, fmt.Errorf("read turn judgments: %w", err)
	}
	leads, err := d.loadLeadDirectory()
	if err != nil {
		return catalogViewState{}, fmt.Errorf("read project leads: %w", err)
	}
	held, err := d.heldWorkBySession()
	if err != nil {
		return catalogViewState{}, fmt.Errorf("read held work: %w", err)
	}
	return catalogViewState{archive: archive, attention: attention, marks: marks, reads: reads, turnEnds: turnEnds, asks: asks, notices: notices, judgments: judgments, leads: leads, held: held}, nil
}

// settleArchiveActivity unarchives each archived session that shows activity
// begun after its archive, together with its project, so nothing that needs
// the person stays hidden. It runs over every row before any row's flags are
// set, so one session's activity reaches all rows of its project. It reports
// whether a project was unarchived.
func (d *Daemon) settleArchiveActivity(rows []dashboardSession, view catalogViewState) bool {
	projectCleared := false
	for _, row := range rows {
		projectID := ""
		if row.Project != nil {
			projectID = row.Project.LocalID
		}
		queued := row.QueueCount > 0
		delivered := view.archive.Delivered[row.ID]
		reason := ""
		if at, archived := view.archive.Sessions[row.ID]; archived {
			queued = view.archive.Queued[row.ID]
			reason = archiveActivity(row, at, queued, delivered, view.attention[row.ID])
		}
		projectReason := ""
		if at, archived := view.archive.Projects[projectID]; archived {
			projectReason = archiveActivity(row, at, queued, delivered, view.attention[row.ID])
		}
		if reason == "" && projectReason == "" {
			continue
		}
		clearSession, clearProject := "", ""
		if reason != "" {
			clearSession = row.ID
		}
		if projectReason != "" {
			clearProject = projectID
		}
		if err := d.Registry.ClearArchiveForActivity(clearSession, clearProject); err != nil {
			d.log.Printf("unarchive active session %s: %s", d.resolveDisplay(row.ID), err)
			continue
		}
		result := "unarchived: " + reason
		if reason == "" {
			result = "unarchived its project: " + projectReason
		} else {
			delete(view.archive.Sessions, row.ID)
		}
		d.log.Printf("%s %s", result, d.resolveDisplay(row.ID))
		_ = d.Registry.RecordHistory(registry.HistoryEntry{Kind: "session-operation", SessionID: row.ID, Result: result})
		if projectReason != "" {
			delete(view.archive.Projects, projectID)
			for id, by := range view.archive.ByProject {
				if by == projectID {
					delete(view.archive.Sessions, id)
					delete(view.archive.ByProject, id)
				}
			}
			projectCleared = true
		}
	}
	return projectCleared
}

// archiveActivity is why a row archived at archivedAt is active again, empty
// when it is not. A row counts as working only when its busy status was read
// from the surface after the archive: the archive stops the run first, and a
// row read before the stop (a stored projection, a pass that listed before it)
// still shows the turn the stop ended. A Claude turn its archive closed can
// leave the row busy with no process, so only a current row counts. A message
// delivered after the archive counts on its own: its turn can end before any
// pass sees it, and Claude's session record does not move LastActive. A
// request opened after the archive counts even on a row that reads as
// unavailable, so it is never hidden.
func archiveActivity(row dashboardSession, archivedAt time.Time, queued bool, deliveredAt, askedAt time.Time) string {
	after := func(at time.Time) bool { return afterArchive(at, archivedAt) }
	switch {
	case queued:
		return "work was queued for it"
	case after(deliveredAt):
		return "a message was delivered to it"
	case row.WaitingOn != nil && after(row.WaitingOn.Since):
		return "it is waiting on the person"
	case row.Status == surface.StatusBusy && row.Current && after(row.StatusReadAt):
		return "it is working"
	case after(askedAt):
		return "it asked the person"
	case after(row.LastActive):
		return "it was active after the archive"
	}
	return ""
}

// afterArchive reports whether at falls in a later millisecond than an
// archive recorded at archivedAt. The registry keeps archive times to the
// millisecond, so an instant earlier in the archive's own millisecond would
// otherwise read as after it.
func afterArchive(at, archivedAt time.Time) bool {
	return at.Truncate(time.Millisecond).After(archivedAt)
}

// applyCatalogView sets the row's archive flags and turn from the view.
// Presence (current) stays as the surface computed it.
func applyCatalogView(row *dashboardSession, view catalogViewState) {
	applyCatalogViewTurn(row, view, view.turnOf(row.ID))
}

// applyCatalogViewTurn is applyCatalogView with the row's turn read apart from
// the view. The turn replaces whatever turn the row held, so a stored row
// rewritten after a new turn opens drops the wait it was stored with.
func applyCatalogViewTurn(row *dashboardSession, view catalogViewState, turn registry.SessionTurn) {
	archived, projectArchived := catalogViewArchive(row, view)
	if row.Project != nil {
		project := *row.Project
		project.Archived = projectArchived
		row.Project = &project
	}
	row.Archived = archived
	mark := view.marks[row.ID]
	row.PinnedAt = mark.PinnedAt
	row.Snooze = snoozeRow(mark.Snooze)
	row.ReadState = nil
	if read, ok := view.reads[row.ID]; ok {
		row.ReadState = &read
	}
	row.EndTurn, row.Ask, row.TurnCompletion = endTurnRow(turn.End), askRow(turn.Ask), nil
	if turn.Notice != nil {
		row.TurnCompletion = turnCompletionRow(*turn.Notice)
	}
	row.TurnState = turnStateOf(row, turn.Judgment, view.leads)
	row.HeldWork = view.held[row.ID]
}

func (v catalogViewState) turnOf(id string) registry.SessionTurn {
	var turn registry.SessionTurn
	if end, ok := v.turnEnds[id]; ok {
		turn.End = &end
	}
	if ask, ok := v.asks[id]; ok {
		turn.Ask = &ask
	}
	if judgment, ok := v.judgments[id]; ok {
		turn.Judgment = &judgment
	}
	if notice, ok := v.notices[id]; ok {
		turn.Notice = &notice
	}
	return turn
}

// catalogViewArchive reports whether the view archives the row, and whether
// it archives the row's project.
func catalogViewArchive(row *dashboardSession, view catalogViewState) (bool, bool) {
	_, sessionArchived := view.archive.Sessions[row.ID]
	projectArchived := false
	if row.Project != nil {
		_, projectArchived = view.archive.Projects[row.Project.LocalID]
	}
	return sessionArchived || projectArchived, projectArchived
}

// dashboardProject is one project across every host: each checkout is one
// host's project with the same key, or the host's only checkout of a project
// without one. It is archived when every checkout is. Coordinators lists the
// project's coordinator on each host that has one; more than one is a
// conflict.
type dashboardProject struct {
	ID           string                             `json:"id"`
	DisplayName  string                             `json:"displayName"`
	Kind         string                             `json:"kind"`
	Key          string                             `json:"key,omitempty"`
	LedgerKey    string                             `json:"ledgerKey,omitempty"`
	Repository   *project.Repository                `json:"repository,omitempty"`
	Checkouts    []dashboardProjectCheckout         `json:"checkouts"`
	Coordinators []dashboardProjectCoordinator      `json:"coordinators"`
	LastActive   time.Time                          `json:"lastActive,omitzero"`
	SessionCount int                                `json:"sessionCount"`
	Archived     bool                               `json:"archived"`
	Linked       []projectresolve.CatalogProjectRef `json:"linked,omitempty"`
	// LinkHeld is why this host keeps the project apart although a link joins it into another.
	LinkHeld    string                             `json:"linkHeld,omitempty"`
	SameHistory []projectresolve.CatalogProjectRef `json:"sameHistory,omitempty"`
	// MoveRefused is why the project kept its id rather than taking its
	// folder's repository key.
	MoveRefused *registry.ProjectMoveRefusal `json:"moveRefused,omitempty"`
	// MCP is "off" when terminal sessions of the project get no Agenthail tools.
	MCP            string                 `json:"mcp"`
	WorktreeBase   string                 `json:"worktreeBase,omitempty"`
	WorktreePrefix string                 `json:"worktreePrefix,omitempty"`
	Rules          *dashboardProjectRules `json:"rules,omitempty"`
	// Accounts is the proxy account each surface's sessions in the project
	// start on, by surface.
	Accounts map[string]registry.AccountPin `json:"accounts,omitempty"`
}

// dashboardProjectCoordinator is one host's coordinator of a project.
// SessionID is empty until its first message starts it.
type dashboardProjectCoordinator struct {
	Host      dashboardHost             `json:"host"`
	Name      string                    `json:"name"`
	Surface   string                    `json:"surface"`
	SessionID string                    `json:"sessionId,omitempty"`
	ChangedBy string                    `json:"changedBy,omitempty"`
	ChangedAt time.Time                 `json:"changedAt"`
	Replaced  *dashboardLeadReplacement `json:"replaced,omitempty"`
	Hears     bool                      `json:"hears,omitempty"`
}

type dashboardProjectCheckout struct {
	Host         dashboardHost                     `json:"host"`
	ProjectID    string                            `json:"projectId"`
	RootPath     string                            `json:"rootPath"`
	Added        bool                              `json:"added"`
	SessionCount int                               `json:"sessionCount"`
	Archived     bool                              `json:"archived"`
	LinkedFrom   *projectresolve.CatalogProjectRef `json:"linkedFrom,omitempty"`
}

// catalogScopes lists the session scopes every client renders. A scope counts
// session families: a subagent belongs to its root's family when the root is
// listed.
var catalogScopes = []string{"running", "current", "recent", "all", "archived"}

func validCatalogScope(scope string) bool {
	if scope == "" {
		return true
	}
	for _, known := range catalogScopes {
		if scope == known {
			return true
		}
	}
	return false
}

func catalogScopeMatches(scope string, row dashboardSession) bool {
	return ScopeMatches(scope, SessionWorking(row.Status, row.Subagents) && !presentationNeedsYou(&row), row.Current || !row.PinnedAt.IsZero(), row.Archived)
}

// SessionWorking reports whether a session or one of its observed subagents is
// working.
func SessionWorking(status surface.SessionStatus, subagents *surface.SubagentRollup) bool {
	return status == surface.StatusBusy || subagents != nil && subagents.Working > 0
}

// ScopeMatches is the one definition of the session scopes, applied to the
// flags the owning daemon computed for a row. An empty scope matches every
// row.
func ScopeMatches(scope string, working, current, archived bool) bool {
	switch scope {
	case "running":
		return !archived && working
	case "current", "recent":
		return !archived && current
	case "all":
		return !archived
	case "archived":
		return archived
	default:
		return true
	}
}

func catalogScopeCounts(rows []dashboardSession) map[string]int {
	listed := make(map[string]bool, len(rows))
	for _, row := range rows {
		listed[row.ID] = true
	}
	family := func(row dashboardSession) string {
		if row.Subagent != nil && row.Subagent.RootID != "" && listed[row.Subagent.RootID] {
			return row.Subagent.RootID
		}
		return row.ID
	}
	counts := make(map[string]int, len(catalogScopes))
	for _, scope := range catalogScopes {
		matched := map[string]bool{}
		for _, row := range rows {
			if catalogScopeMatches(scope, row) {
				matched[family(row)] = true
			}
		}
		counts[scope] = len(matched)
	}
	return counts
}

// catalogProjects groups the rows by project, adds this host's unlisted
// projects, its added projects and its coordinators' projects that have no
// sessions yet, and names each project's coordinators. A paired host's coordinator is listed on a project
// this host shows. A coordinator whose folder this host now lists under
// another project, after its repository's origin changed, belongs to no
// listed project; 'coordinator list' marks it. One whose project was kept
// apart from that project (keptApart) stays listed as its own.
func catalogProjects(rows []dashboardSession, unlisted []*projectresolve.CatalogProject, records []registry.ProjectRecord, coordinators []registry.CoordinatorSpec, keptApart map[string]bool, links projectresolve.ProjectLinkSet, archived map[string]time.Time, local dashboardHost, hostRef func(string) dashboardHost, rootHistory func(string) *projectresolve.CatalogHistory, hears func(registry.CoordinatorSpec) bool) []dashboardProject {
	byID := map[string]*dashboardProject{}
	order := []string{}
	named := map[string]bool{}
	histories := projectHistories{}
	entry := func(found *projectresolve.CatalogProject) *dashboardProject {
		found = links.Apply(found)
		project, ok := byID[found.ID]
		if !ok {
			project = &dashboardProject{ID: found.ID, DisplayName: found.DisplayName, Kind: found.Kind, Key: found.Key, LinkHeld: links.Held[found.ID]}
			byID[found.ID] = project
			order = append(order, found.ID)
		}
		if found.LinkedFrom == nil && !named[found.ID] {
			named[found.ID] = true
			project.DisplayName, project.Kind, project.Key, project.Repository = found.DisplayName, found.Kind, found.Key, found.Repository
		}
		if found.LinkedFrom != nil && !slices.ContainsFunc(project.Linked, func(ref projectresolve.CatalogProjectRef) bool { return ref.ID == found.LinkedFrom.ID }) {
			project.Linked = append(project.Linked, *found.LinkedFrom)
		}
		return project
	}
	checkout := func(project *dashboardProject, host dashboardHost, found *projectresolve.CatalogProject) *dashboardProjectCheckout {
		for index := range project.Checkouts {
			if project.Checkouts[index].Host.ID == host.ID && project.Checkouts[index].ProjectID == found.LocalID {
				return &project.Checkouts[index]
			}
		}
		found = links.Apply(found)
		histories.add(found, host)
		project.Checkouts = append(project.Checkouts, dashboardProjectCheckout{Host: host, ProjectID: found.LocalID, RootPath: found.RootPath, Added: found.Added, Archived: found.Archived, LinkedFrom: found.LinkedFrom})
		return &project.Checkouts[len(project.Checkouts)-1]
	}
	for _, row := range rows {
		if row.Project == nil || row.Project.ID == "" {
			continue
		}
		host := local
		if row.Host != nil {
			host = *row.Host
		}
		project := entry(row.Project)
		at := checkout(project, host, row.Project)
		if row.Archived || (row.Subagent != nil && row.Subagent.ParentID != "") {
			continue
		}
		project.SessionCount++
		at.SessionCount++
		if row.LastActive.After(project.LastActive) {
			project.LastActive = row.LastActive
		}
	}
	for _, found := range unlisted {
		_, found.Archived = archived[found.LocalID]
		checkout(entry(found), local, found)
	}
	for _, record := range records {
		if !record.Added {
			continue
		}
		found := projectresolve.AddedCatalogProject(record, false)
		found.Archived = !record.ArchivedAt.IsZero()
		found.History = rootHistory(record.WorkspaceRoot)
		project := entry(found)
		checkout(project, local, found)
	}
	localRoots := map[string]bool{}
	for _, project := range byID {
		for _, at := range project.Checkouts {
			if at.Host.ID == local.ID {
				localRoots[at.RootPath] = true
			}
		}
	}
	for _, spec := range coordinators {
		if spec.HostID != "" {
			continue
		}
		if _, listed := byID[links.IdOf(spec.ProjectID)]; listed || localRoots[spec.ProjectRoot] && !keptApart[spec.ProjectID] {
			continue
		}
		found := coordinatorCatalogProject(spec)
		_, found.Archived = archived[found.LocalID]
		checkout(entry(found), local, found)
	}
	for _, spec := range coordinators {
		project, listed := byID[links.IdOf(spec.ProjectID)]
		if !listed {
			continue
		}
		host := local
		if spec.HostID != "" {
			host = hostRef(spec.HostID)
		}
		project.Coordinators = append(project.Coordinators, dashboardProjectCoordinator{Host: host, Name: spec.Name, Surface: spec.Surface, SessionID: spec.SessionID, ChangedBy: spec.ChangedBy, ChangedAt: spec.ChangedAt, Hears: hears(spec)})
	}
	histories.suggest(byID, order)
	projects := make([]dashboardProject, 0, len(order))
	for _, id := range order {
		project := byID[id]
		if project.Coordinators == nil {
			project.Coordinators = []dashboardProjectCoordinator{}
		}
		sort.SliceStable(project.Coordinators, func(i, j int) bool {
			left, right := project.Coordinators[i], project.Coordinators[j]
			if (left.Host.ID == local.ID) != (right.Host.ID == local.ID) {
				return left.Host.ID == local.ID
			}
			return left.Host.Name < right.Host.Name
		})
		project.Archived = true
		for _, at := range project.Checkouts {
			project.Archived = project.Archived && at.Archived
		}
		sort.SliceStable(project.Checkouts, func(i, j int) bool {
			left, right := project.Checkouts[i], project.Checkouts[j]
			if (left.Host.ID == local.ID) != (right.Host.ID == local.ID) {
				return left.Host.ID == local.ID
			}
			if left.Host.Name != right.Host.Name {
				return left.Host.Name < right.Host.Name
			}
			return left.RootPath < right.RootPath
		})
		projects = append(projects, *project)
	}
	sort.SliceStable(projects, func(i, j int) bool {
		return projectNameBefore(projects[i].DisplayName, projects[i].ID, projects[j].DisplayName, projects[j].ID)
	})
	return projects
}

// coordinatorCatalogProject is the project of this host's coordinator spec
// when no session or added project names it. Added projects are always
// listed, so it is a repository's project, rooted at its main checkout.
func coordinatorCatalogProject(spec registry.CoordinatorSpec) *projectresolve.CatalogProject {
	found := &projectresolve.CatalogProject{ID: spec.ProjectID, LocalID: projectresolve.CatalogImplicitProjectID(spec.ProjectRoot), DisplayName: projectresolve.CatalogProjectName(spec.ProjectRoot), RootPath: spec.ProjectRoot, Kind: projectresolve.CatalogProjectGit}
	if found.ID != found.LocalID {
		found.Key = found.ID
	}
	return found
}

// coordinatorHostRef names a paired host for a mirrored coordinator. A host
// removed since keeps its id as its name until its rows are dropped.
func (d *Daemon) coordinatorHostRef(hostID string) dashboardHost {
	if host, found := d.pairedHost(hostID); found {
		return host.ref()
	}
	return dashboardHost{ID: hostID, Name: hostID, State: hostStateUnreachable}
}

// requestObservation runs the observer pass now instead of at its next tick,
// so a session that just went idle receives its queued messages and its
// completion is published without waiting out the poll interval.
func (d *Daemon) requestObservation() {
	select {
	case d.observerNudge <- struct{}{}:
	default:
	}
}

func (d *Daemon) requestCatalogDiscovery() {
	select {
	case d.catalogNudge <- struct{}{}:
	default:
	}
}

func (d *Daemon) doProjectAction(ctx context.Context, p principal, request projectRequest) (actionResult, error) {
	switch request.Action {
	case "project-add":
		if request.Join != "" {
			return d.doProjectJoin(ctx, request)
		}
		project, created, err := d.addProject(ctx, request.Path, request.Title)
		var missing *folderNotFoundError
		var handOver registry.ProjectHandOverError
		switch {
		case errors.As(err, &missing):
			return actionResult{}, actionFailed(http.StatusBadRequest, "folder_not_found", err.Error())
		case errors.As(err, &handOver):
			return actionResult{}, actionFailed(http.StatusConflict, "project_state_conflict", err.Error())
		case err != nil:
			return actionResult{}, invalidRequest(err.Error())
		default:
			return actionOK(map[string]any{"ok": true, "project": project, "created": created}), nil
		}
	case "project-share":
		return d.doProjectShare(ctx, request)
	case "project-join":
		return d.doProjectJoinFolder(ctx, request)
	case "project-unjoin":
		return d.doProjectUnjoin(request)
	case "project-link":
		return d.doProjectLink(request)
	case "project-unlink":
		return d.doProjectUnlink(request)
	case "project-setting":
		return d.doProjectSetting(ctx, p, request)
	case "project-remove", "project-archive", "project-unarchive", "project-rename":
	default:
		return actionResult{}, invalidRequest("unknown project action")
	}
	if request.ProjectID == "" {
		return actionResult{}, invalidRequest("projectId is required")
	}
	title := strings.TrimSpace(request.Title)
	if request.Action == "project-rename" && (title == "" || len(title) > projectTitleLimit) {
		return actionResult{}, invalidRequest(fmt.Sprintf("a project name is 1 to %d characters", projectTitleLimit))
	}
	if request.Action == "project-remove" {
		d.projectWrites.Lock()
		defer d.projectWrites.Unlock()
	}
	targets, err := d.localProjectCheckouts(request.ProjectID)
	if err != nil {
		return actionResult{}, actionFailed(http.StatusInternalServerError, "registry_error", err.Error())
	}
	if request.Action == "project-remove" {
		return d.removeProject(ctx, request.ProjectID, targets)
	}
	if request.Action == "project-archive" {
		return d.doProjectArchive(ctx, request, targets)
	}
	var checkouts []map[string]any
	failed, changed := false, false
	for _, target := range targets {
		result := map[string]any{"host": d.localHost().Name, "projectId": target.ID, "rootPath": target.WorkspaceRoot, "ok": true}
		if request.Action == "project-rename" {
			if !target.Added {
				continue
			}
			if err := d.Registry.SetProjectTitle(target.ID, title); err != nil {
				result["ok"], result["error"] = false, err.Error()
				failed = true
			}
		} else if runs, err := d.unarchiveProjectCheckout(ctx, target.ID); err != nil {
			result["ok"], result["error"] = false, err.Error()
			failed = true
		} else if len(runs) > 0 {
			result["runs"] = runs
		}
		changed = changed || result["ok"] == true
		checkouts = append(checkouts, result)
	}
	if len(checkouts) > 0 {
		d.publishCatalogPresence()
		// A catalog pass that read the project state before this change may
		// still publish its rows; the pass this requests runs after it and
		// settles them.
		d.requestCatalogDiscovery()
	}
	// A paired host forwarding this action changes only its own checkouts,
	// so the action never travels back.
	listed := len(targets) > 0
	if _, fromHost := requestingHost(ctx); !fromHost {
		hostIDs, err := d.Registry.CatalogProjectHosts(request.ProjectID)
		if err != nil {
			return actionResult{}, actionFailed(http.StatusInternalServerError, "registry_error", err.Error())
		}
		for _, hostID := range hostIDs {
			listed = true
			result := map[string]any{"host": hostID, "ok": true}
			host, found := d.pairedHost(hostID)
			if !found {
				result["ok"], result["error"] = false, "host is no longer paired"
				failed = true
				checkouts = append(checkouts, result)
				continue
			}
			result["host"] = host.record.Name
			body := map[string]any{"action": request.Action, "projectId": request.ProjectID}
			if request.Action == "project-rename" {
				body["title"] = title
			}
			status, code, err := d.forwardProjectAction(ctx, host, body)
			switch {
			case err != nil:
				result["ok"], result["error"] = false, err.Error()
				failed = true
			case request.Action == "project-rename" && status == http.StatusConflict && code == "project_not_added":
				continue
			default:
				changed = true
			}
			checkouts = append(checkouts, result)
		}
	}
	switch {
	case !listed:
		return actionResult{}, actionFailed(http.StatusNotFound, "project_not_found", d.projectNotListed(request.ProjectID))
	case !changed && !failed:
		return actionResult{}, actionFailed(http.StatusConflict, "project_not_added", "project "+request.ProjectID+" was not added on any host, so it has no name of its own; add its folder as a project to name it")
	}
	status := http.StatusOK
	if failed {
		status = http.StatusBadGateway
	}
	answer := map[string]any{"ok": !failed, "projectId": request.ProjectID, "checkouts": checkouts}
	if request.Action == "project-rename" {
		answer["title"] = title
	} else {
		answer["archived"] = false
	}
	return actionResult{Status: status, Body: answer}, nil
}

const projectTitleLimit = 120

type projectRequest struct {
	Action      string
	ProjectID   string
	Path        string
	Title       string
	Survivor    string
	Setting     string
	Value       string
	Surface     string
	Proxy       string
	Host        string
	Join        string
	JoinKey     string
	LedgerOwner string
	Check       bool
	// SourceSessionID is the session that ran the command, if one did.
	SourceSessionID string
}

// localProjectCheckouts lists this host's projects a project id names: the
// project with that local id, or every one with that key.
func (d *Daemon) localProjectCheckouts(projectID string) ([]registry.ProjectRecord, error) {
	records, err := d.Registry.ListProjects()
	if err != nil {
		return nil, err
	}
	seen := map[string]bool{}
	var targets []registry.ProjectRecord
	for _, record := range records {
		if record.ID == projectID || (record.Added && record.Key == projectID) {
			targets = append(targets, record)
			seen[record.ID] = true
		}
	}
	raws, err := d.Registry.CatalogLocalProjects(projectID)
	if err != nil {
		return nil, err
	}
	for _, raw := range raws {
		var found projectresolve.CatalogProject
		if json.Unmarshal(raw, &found) != nil || found.LocalID == "" || seen[found.LocalID] {
			continue
		}
		seen[found.LocalID] = true
		targets = append(targets, registry.ProjectRecord{ID: found.LocalID, WorkspaceRoot: found.RootPath, Title: found.DisplayName, Added: found.Added})
	}
	coordinators, err := d.Registry.LocalCoordinators()
	if err != nil {
		return nil, err
	}
	for _, spec := range coordinators {
		found := coordinatorCatalogProject(spec)
		if found.ID != projectID && found.LocalID != projectID || seen[found.LocalID] || projectRootHeld(records, targets, spec) {
			continue
		}
		seen[found.LocalID] = true
		targets = append(targets, registry.ProjectRecord{ID: found.LocalID, WorkspaceRoot: found.RootPath, Title: found.DisplayName})
	}
	return targets, nil
}

// projectRootHeld reports whether a coordinator's project is already a project
// of this host: an added project with its id, key or folder, or a listed
// project at its folder. Then the coordinator names that project, or one its
// folder no longer resolves to, and stands for no project of its own.
func projectRootHeld(records, listed []registry.ProjectRecord, spec registry.CoordinatorSpec) bool {
	for _, record := range records {
		if record.Added && (record.ID == spec.ProjectID || record.Key == spec.ProjectID || record.WorkspaceRoot == spec.ProjectRoot) {
			return true
		}
	}
	for _, record := range listed {
		if record.WorkspaceRoot == spec.ProjectRoot {
			return true
		}
	}
	return false
}

// doProjectArchive archives a project on every host that lists it, or on
// none: each host first names its sessions that hold the project, and any
// holder refuses the archive before a host changes anything. A host that
// cannot be checked is left unarchived and listed. A request with Check only
// names this host's holders.
func (d *Daemon) doProjectArchive(ctx context.Context, request projectRequest, targets []registry.ProjectRecord) (actionResult, error) {
	holders, err := d.projectHolders(targets)
	if err != nil {
		return actionResult{}, actionFailed(http.StatusInternalServerError, "registry_error", err.Error())
	}
	if request.Check {
		return actionOK(map[string]any{"ok": true, "projectId": request.ProjectID, "holders": holders}), nil
	}
	var checkouts []map[string]any
	var checked []*pairedHost
	failed, listed := false, len(targets) > 0
	if _, fromHost := requestingHost(ctx); !fromHost {
		hostIDs, err := d.Registry.CatalogProjectHosts(request.ProjectID)
		if err != nil {
			return actionResult{}, actionFailed(http.StatusInternalServerError, "registry_error", err.Error())
		}
		for _, hostID := range hostIDs {
			listed = true
			host, found := d.pairedHost(hostID)
			if !found {
				checkouts = append(checkouts, map[string]any{"host": hostID, "ok": false, "error": "host is no longer paired"})
				failed = true
				continue
			}
			held, err := d.remoteProjectHolders(ctx, host, request.ProjectID)
			if err != nil {
				checkouts = append(checkouts, map[string]any{"host": host.record.Name, "ok": false, "error": "its sessions could not be checked, so the project was not archived there: " + err.Error()})
				failed = true
				continue
			}
			holders = append(holders, held...)
			checked = append(checked, host)
		}
	}
	if !listed {
		return actionResult{}, actionFailed(http.StatusNotFound, "project_not_found", d.projectNotListed(request.ProjectID))
	}
	if len(holders) > 0 {
		return actionResult{}, projectBusy(request.ProjectID, holders)
	}
	holders, local, localFailed, err := d.archiveLocalCheckouts(ctx, targets)
	if err != nil {
		return actionResult{}, actionFailed(http.StatusInternalServerError, "registry_error", err.Error())
	}
	if len(holders) > 0 {
		return actionResult{}, projectBusy(request.ProjectID, holders)
	}
	checkouts, failed = append(checkouts, local...), failed || localFailed
	for _, host := range checked {
		result := map[string]any{"host": host.record.Name, "ok": true}
		if _, _, err := d.forwardProjectAction(ctx, host, map[string]any{"action": request.Action, "projectId": request.ProjectID}); err != nil {
			result["ok"], result["error"] = false, err.Error()
			failed = true
		}
		checkouts = append(checkouts, result)
	}
	if len(targets) > 0 {
		d.publishCatalogPresence()
		d.requestCatalogDiscovery()
	}
	status := http.StatusOK
	if failed {
		status = http.StatusBadGateway
	}
	return actionResult{Status: status, Body: map[string]any{"ok": !failed, "projectId": request.ProjectID, "checkouts": checkouts, "archived": true}}, nil
}

func projectBusy(projectID string, holders []projectHolder) error {
	named := make([]string, len(holders))
	for i, holder := range holders {
		named[i] = fmt.Sprintf("%s on %s %s", holder.Name, holder.Host, holder.Reason)
	}
	return &actionError{Status: http.StatusConflict, Code: "project_busy", Message: "project " + projectID + " was not archived: " + strings.Join(named, "; "), Extra: map[string]any{"holders": holders}}
}

type projectHolder struct {
	Host      string `json:"host"`
	SessionID string `json:"sessionId"`
	Name      string `json:"name"`
	Reason    string `json:"reason"`
}

// projectHolders names the unarchived sessions of this host's checkouts that
// are mid-turn or wait on the person, read afresh rather than from the last
// published row. A busy session with no process behind it is not mid-turn; an
// open request holds even on a row that reads as unavailable, since the
// archive would hide it.
func (d *Daemon) projectHolders(targets []registry.ProjectRecord) ([]projectHolder, error) {
	asks, err := d.Registry.OpenAsks()
	if err != nil {
		return nil, err
	}
	waiting := map[string]bool{}
	for _, ask := range asks {
		if registry.AskWaitsOnPerson(ask) && ask.Origin != registry.AskOriginDelivery {
			waiting[ask.SessionID] = true
		}
	}
	config, err := dashconfig.Load()
	if err != nil {
		return nil, err
	}
	now := time.Now()
	holders := []projectHolder{}
	for _, target := range targets {
		sessions, err := d.Registry.ProjectSessions(target.ID)
		if err != nil {
			return nil, err
		}
		for _, listed := range sessions {
			if listed.Archived {
				continue
			}
			session, err := d.Registry.Session(listed.ID)
			if err != nil {
				return nil, err
			}
			var row dashboardSession
			_ = json.Unmarshal(listed.Projection, &row)
			working := false
			if session.Status == surface.StatusBusy {
				working = row.Current
				if adapter, err := d.adapters().For(session); err == nil {
					working, _ = surface.PresenceFor(adapter, *session, surface.PresenceInput{Open: row.Open, Now: now, CodexRecentHours: config.CodexRecentHours})
				}
			}
			reason := ""
			switch {
			case working:
				reason = "is mid-turn"
			case waiting[session.ID] || row.WaitingOn != nil:
				reason = "is waiting on the person"
			default:
				continue
			}
			holders = append(holders, projectHolder{Host: d.localHost().Name, SessionID: session.ID, Name: d.resolveDisplay(session.ID), Reason: reason})
		}
	}
	return holders, nil
}

func (d *Daemon) remoteProjectHolders(ctx context.Context, host *pairedHost, projectID string) ([]projectHolder, error) {
	answer, err := d.callProjectAction(ctx, host, map[string]any{"action": "project-archive", "projectId": projectID, "check": true})
	if err != nil {
		return nil, err
	}
	if answer.status != http.StatusOK {
		return nil, fmt.Errorf("%s answered %d: %s", host.record.Name, answer.status, strings.TrimSpace(string(answer.payload)))
	}
	var checked struct {
		Holders *[]projectHolder `json:"holders"`
	}
	if err := json.Unmarshal(answer.payload, &checked); err != nil || checked.Holders == nil {
		return nil, fmt.Errorf("%s answered with no list of the sessions that hold the project; an Agenthail older than this one archives instead of checking, so update it", host.record.Name)
	}
	holders := *checked.Holders
	for i := range holders {
		holders[i].Host = host.record.Name
	}
	return holders, nil
}

// archiveLocalCheckouts archives this host's checkouts and each of their
// sessions as a session archive does, marked as the project's. It holds every
// session's send gate, in id order, and names the holders again under them, so
// no send starts a turn between that check and the archive; a holder refuses
// it before anything changes. A session that cannot be stopped leaves its
// checkout unarchived.
func (d *Daemon) archiveLocalCheckouts(ctx context.Context, targets []registry.ProjectRecord) ([]projectHolder, []map[string]any, bool, error) {
	members := map[string][]string{}
	var gated []string
	for _, target := range targets {
		sessions, err := d.Registry.ProjectSessions(target.ID)
		if err != nil {
			return nil, nil, false, err
		}
		for _, session := range sessions {
			if !session.Archived {
				members[target.ID] = append(members[target.ID], session.ID)
				gated = append(gated, session.ID)
			}
		}
	}
	slices.Sort(gated)
	var settles []func()
	defer func() {
		for _, settle := range settles {
			settle()
		}
	}()
	for _, id := range slices.Compact(gated) {
		release, _ := d.sendGates.acquire(id, true)
		defer release()
	}
	holders, err := d.projectHolders(targets)
	if err != nil || len(holders) > 0 {
		return holders, nil, false, err
	}
	var checkouts []map[string]any
	failed := false
	for _, target := range targets {
		result := map[string]any{"host": d.localHost().Name, "projectId": target.ID, "rootPath": target.WorkspaceRoot, "ok": true}
		var unarchived []string
		for _, id := range members[target.ID] {
			session, err := d.Registry.Session(id)
			if err == nil {
				var settle func()
				if _, settle, err = d.archiveSessionGated(ctx, principal{}, session, target.ID); err == nil {
					settles = append(settles, settle)
				}
			}
			if err != nil {
				unarchived = append(unarchived, fmt.Sprintf("%s: %s", d.resolveDisplay(id), err))
			}
		}
		if len(unarchived) > 0 {
			err = fmt.Errorf("the project was not archived because these sessions could not be: %s", strings.Join(unarchived, "; "))
		} else {
			err = d.Registry.ArchiveProject(target, time.Now().UTC())
		}
		if err != nil {
			result["ok"], result["error"] = false, err.Error()
			failed = true
		}
		checkouts = append(checkouts, result)
	}
	return nil, checkouts, failed, nil
}

// projectNotListed refuses an action on a project id this host does not
// list. A project's id follows its repository, so a client holding an id from
// before an origin change is told to refresh rather than reaching whatever
// project is in that folder now.
func (d *Daemon) projectNotListed(projectID string) string {
	return fmt.Sprintf("project %s is not listed on %s; it may be listed under another id now, for example after its repository's origin changed; refresh the project list and try again", projectID, d.hostIdentity().Name)
}

// removeProject removes one added project of this host. Its sessions move to
// the next project that contains them on the following catalog pass.
func (d *Daemon) removeProject(ctx context.Context, projectID string, targets []registry.ProjectRecord) (actionResult, error) {
	var added []registry.ProjectRecord
	for _, target := range targets {
		if target.Added {
			added = append(added, target)
		}
	}
	switch len(added) {
	case 0:
		if len(targets) > 0 {
			return actionResult{}, actionFailed(http.StatusConflict, "project_not_added", "project "+projectID+" was not added, so it cannot be removed; archive it to hide it")
		}
		return actionResult{}, actionFailed(http.StatusNotFound, "project_not_found", d.projectNotListed(projectID))
	case 1:
	default:
		roots := make([]string, 0, len(added))
		for _, target := range added {
			roots = append(roots, target.ID+" ("+target.WorkspaceRoot+")")
		}
		return actionResult{}, actionFailed(http.StatusConflict, "project_ambiguous", "project "+projectID+" names several added folders on this host: "+strings.Join(roots, ", ")+"; remove one by its id")
	}
	fallback := ""
	records, err := d.Registry.ListProjects()
	if err != nil {
		return actionResult{}, actionFailed(http.StatusInternalServerError, "registry_error", err.Error())
	}
	// A worktree project, or a folder inside one, hands nothing to the
	// repository's project, which keeps a lead and ledger of its own; a
	// joined checkout leaves its lead and ledger to the project's other
	// checkouts.
	if !added[0].Worktree && !added[0].Joined && !insideWorktreeProject(records, added[0].WorkspaceRoot) {
		repository, notRepository, err := projectresolve.ResolveCatalogRepository(ctx, added[0].WorkspaceRoot, nil, projectAddGitTimeout)
		if err == nil {
			err = d.rememberRepositoryKey(&repository)
		}
		switch {
		case err == nil:
			fallback = implicitProjectID(repository, added[0].WorkspaceRoot)
		case notRepository || folderGone(added[0].WorkspaceRoot):
		default:
			return actionResult{}, invalidRequest("read repository for " + added[0].WorkspaceRoot + ": " + err.Error() + "; the project is still added")
		}
	}
	outcome, err := d.Registry.RemoveProject(added[0].ID, fallback)
	var handOver registry.ProjectHandOverError
	switch {
	case errors.As(err, &handOver):
		return actionResult{}, actionFailed(http.StatusConflict, "project_state_conflict", err.Error())
	case err != nil:
		return actionResult{}, actionFailed(http.StatusInternalServerError, "registry_error", err.Error())
	}
	d.projectMovesApplied([]registry.ProjectMoveOutcome{outcome})
	d.requestCatalogDiscovery()
	d.wakeWorkClean()
	return actionOK(map[string]any{"ok": true, "projectId": added[0].ID, "rootPath": added[0].WorkspaceRoot}), nil
}

func folderGone(path string) bool {
	_, err := os.Stat(path)
	return errors.Is(err, os.ErrNotExist)
}

// forwardProjectAction runs a project action on a paired host. A refusal is
// returned as its status and error code; only a host that cannot answer is
// an error.
func (d *Daemon) forwardProjectAction(ctx context.Context, host *pairedHost, request map[string]any) (int, string, error) {
	answer, err := d.callProjectAction(ctx, host, request)
	if err != nil {
		return 0, "", err
	}
	if answer.status == http.StatusOK {
		return answer.status, "", nil
	}
	var envelope struct {
		Error struct {
			Code string `json:"code"`
		} `json:"error"`
	}
	_ = json.Unmarshal(answer.payload, &envelope)
	if answer.status == http.StatusConflict && envelope.Error.Code == "project_not_added" {
		return answer.status, envelope.Error.Code, nil
	}
	return answer.status, envelope.Error.Code, fmt.Errorf("%s answered %d: %s", host.record.Name, answer.status, strings.TrimSpace(string(answer.payload)))
}

// callProjectAction runs a project action on a paired host and returns its
// answer, a refusal too; only a host that cannot answer is an error.
func (d *Daemon) callProjectAction(ctx context.Context, host *pairedHost, request map[string]any) (hostAnswer, error) {
	body, err := json.Marshal(request)
	if err != nil {
		return hostAnswer{}, err
	}
	key := actionKey(ctx)
	if key == "" {
		key = "fwd-" + uuid.NewString()
	}
	step, _ := request["action"].(string)
	if request["check"] == true {
		step += "-check"
	}
	header := http.Header{actionIdempotencyHeader: []string{key + ":" + step + ":" + host.record.ID}}
	response, err := host.client.Do(ctx, http.MethodPost, "/api/v1/actions", nil, body, header)
	if err != nil {
		return hostAnswer{}, err
	}
	return d.readHostAnswer(host, response)
}

// stopAndArchive stops a session's run and archives it while holding the
// session's send gate, so a queued send either reaches the session before
// stop ends it or finds the archive and is cancelled. A stop that fails
// leaves the session unarchived.
func (d *Daemon) stopAndArchive(sessionID, projectID string, stop func() (bool, error)) error {
	release, _ := d.sendGates.acquire(sessionID, true)
	defer release()
	return d.archiveGated(sessionID, projectID, stop)
}

// archiveGated records whether stop ended a run, so that unarchiving the
// session brings the run back.
func (d *Daemon) archiveGated(sessionID, projectID string, stop func() (bool, error)) error {
	stopped, err := stop()
	if err != nil {
		return err
	}
	if err := d.Registry.ArchiveStoppedSession(sessionID, projectID, stopped, time.Now().UTC()); err != nil {
		return err
	}
	d.background.start(func(ctx context.Context) { d.closeBrowserTabs(ctx, sessionID) })
	d.releaseSimulators(sessionID)
	return nil
}

func (d *Daemon) doSessionArchive(ctx context.Context, p principal, action string, session *surface.Session) (actionResult, error) {
	sessionID := session.ID
	var run surface.RunStop
	var resumed *runResume
	var err error
	if action == "session-archive" {
		run, err = d.archiveSessionRun(ctx, p, session, "")
		var stopErr *runStopError
		if errors.As(err, &stopErr) {
			return actionResult{}, actionFailed(http.StatusBadGateway, "stop_failed", fmt.Sprintf("%s was not archived because its run could not be stopped: %s", sessionID, stopErr.err))
		}
	} else {
		resumed, err = d.unarchiveSessionRun(ctx, session, func() (bool, error) { return d.Registry.UnarchiveSession(sessionID) })
	}
	if errors.Is(err, sql.ErrNoRows) {
		return actionResult{}, actionFailed(http.StatusNotFound, "not_found", "session not found")
	}
	if err != nil {
		return actionResult{}, actionFailed(http.StatusInternalServerError, "internal_error", err.Error())
	}
	presentCtx, cancelPresent := context.WithTimeout(ctx, surfaceOperationTimeout)
	defer cancelPresent()
	if err := d.presentUnlisted(presentCtx, session); err != nil {
		d.log.Printf("present %s in the catalog: %s", d.resolveDisplay(sessionID), err)
	}
	d.publishCatalogPresence()
	// A catalog pass that read the archive state before this change may still
	// publish its rows; the pass this requests runs after it and settles them.
	d.requestCatalogDiscovery()
	answer := map[string]any{"ok": true, "sessionId": sessionID, "archived": action == "session-archive"}
	if action == "session-archive" {
		answer["run"] = run
	} else if resumed != nil {
		answer["run"] = resumed
	}
	return actionOK(answer), nil
}

// runResume answers an unarchive that brought back, or failed to bring back,
// a run its archive stopped. A failure leaves the session unarchived.
type runResume struct {
	Resumed bool   `json:"resumed"`
	Error   string `json:"error,omitempty"`
}

// unarchiveSessionRun unarchives a session under its send gate and, when the
// archive stopped its run, resumes that run.
func (d *Daemon) unarchiveSessionRun(ctx context.Context, session *surface.Session, unarchive func() (bool, error)) (*runResume, error) {
	release, _ := d.sendGates.acquire(session.ID, true)
	defer release()
	stopped, err := unarchive()
	if err != nil || !stopped {
		return nil, err
	}
	return d.resumeRun(ctx, session), nil
}

// unarchiveProjectCheckout unarchives a checkout and the sessions its archive
// archived, then resumes each run that archive stopped, under its session's
// send gate. A session archived again in between stays archived.
func (d *Daemon) unarchiveProjectCheckout(ctx context.Context, projectID string) (map[string]*runResume, error) {
	stopped, err := d.Registry.UnarchiveProject(projectID)
	if err != nil || len(stopped) == 0 {
		return nil, err
	}
	runs := map[string]*runResume{}
	for _, sessionID := range stopped {
		session, err := d.Registry.Session(sessionID)
		if err != nil {
			runs[sessionID] = &runResume{Error: err.Error()}
			continue
		}
		if resumed, err := d.unarchiveSessionRun(ctx, session, func() (bool, error) {
			archived, err := d.Registry.SessionArchived(sessionID)
			return !archived, err
		}); err != nil {
			runs[sessionID] = &runResume{Error: err.Error()}
		} else if resumed != nil {
			runs[sessionID] = resumed
		}
	}
	return runs, nil
}

func (d *Daemon) resumeRun(ctx context.Context, session *surface.Session) *runResume {
	result := &runResume{Resumed: true}
	if err := d.resumeStoppedRun(ctx, session); err != nil {
		result = &runResume{Error: err.Error()}
	}
	entry := "session-unarchive: resumed the run its archive stopped"
	if !result.Resumed {
		entry = "session-unarchive: the run its archive stopped was not resumed: " + result.Error
	}
	_ = d.Registry.RecordHistory(registry.HistoryEntry{Kind: "session-operation", SessionID: session.ID, Result: entry})
	return result
}

// resumable reports whether unarchiving brings back what stopping the run
// ended: a process the surface can resume, or a goal the stop paused. An
// interrupted Codex turn has nothing to bring back: the thread's next send
// loads it.
func (d *Daemon) resumable(session *surface.Session, run surface.RunStop) bool {
	if run.GoalPaused {
		return true
	}
	adapter, err := d.adapters().For(session)
	if err != nil {
		return false
	}
	_, ok := adapter.(surface.SessionLifecycle)
	return run.Stopped && ok
}

func (d *Daemon) resumeStoppedRun(ctx context.Context, session *surface.Session) error {
	adapter, err := d.adapters().For(session)
	if err != nil {
		return err
	}
	ctx, cancel := context.WithTimeout(ctx, surfaceOperationTimeout)
	defer cancel()
	switch adapter := adapter.(type) {
	case surface.SessionLifecycle:
		addressed := *session
		if _, err := adapter.SessionAction(ctx, session, "resume"); err != nil {
			return err
		}
		return d.dispatcher().RegisterReached(&addressed, session)
	case surface.GoalController:
		active := surface.GoalStatusActive
		return d.dispatcher().UpdateGoal(ctx, adapter, session, surface.GoalUpdate{Status: &active})
	}
	return fmt.Errorf("%s sessions cannot be resumed", session.Surface)
}

type runStopError struct{ err error }

func (e *runStopError) Error() string { return "its run could not be stopped: " + e.err.Error() }

// archiveSessionRun stops a session's run and archives it under its send
// gate, then settles its task and work.
func (d *Daemon) archiveSessionRun(ctx context.Context, p principal, session *surface.Session, projectID string) (surface.RunStop, error) {
	release, _ := d.sendGates.acquire(session.ID, true)
	run, settle, err := d.archiveSessionGated(ctx, p, session, projectID)
	release()
	if err == nil {
		settle()
	}
	return run, err
}

// archiveSessionGated archives a session whose send gate the caller holds and
// returns the settling of its task and work, which runs once the gate is
// released. projectID marks an archive made by archiving the project.
func (d *Daemon) archiveSessionGated(ctx context.Context, p principal, session *surface.Session, projectID string) (surface.RunStop, func(), error) {
	task, found, err := d.Registry.TaskForChild(session.ID)
	if err != nil {
		return surface.RunStop{}, nil, err
	}
	var run surface.RunStop
	var stopErr error
	err = d.archiveGated(session.ID, projectID, func() (bool, error) {
		if run, stopErr = d.stopRun(ctx, session); stopErr == nil {
			d.cancelTaskByParent(p, session.ID)
		}
		return d.resumable(session, run), stopErr
	})
	if stopErr != nil {
		return run, nil, &runStopError{err: stopErr}
	}
	if err != nil {
		return run, nil, err
	}
	return run, func() {
		if found && task.State == registry.TaskRunning {
			d.publishTaskSettled(session.ID, registry.TaskCancelled, "")
		}
		d.settleWork(session.ID, registry.WorkSettledArchived)
		d.wakeWorkClean()
	}, nil
}

// stopRun runs before the archive is written: a session still working is
// unarchived by the next catalog pass, so an archive that left it running
// would not hold.
func (d *Daemon) stopRun(ctx context.Context, session *surface.Session) (surface.RunStop, error) {
	adapter, err := d.adapters().For(session)
	if err != nil {
		return surface.RunStop{}, nil
	}
	stopper, ok := adapter.(surface.RunStopper)
	if !ok {
		return surface.RunStop{}, nil
	}
	ctx, cancel := context.WithTimeout(ctx, surfaceOperationTimeout)
	defer cancel()
	run, err := stopper.StopRun(ctx, session)
	if err != nil {
		return run, err
	}
	if run.Stopped {
		_ = d.Registry.RecordHistory(registry.HistoryEntry{Kind: "session-operation", SessionID: session.ID, Result: "session-archive: stopped its run"})
	}
	if run.GoalPaused {
		_ = d.Registry.RecordHistory(registry.HistoryEntry{Kind: "session-operation", SessionID: session.ID, Result: "session-archive: paused its goal"})
	}
	if run.Leftovers != nil {
		_ = d.Registry.RecordHistory(registry.HistoryEntry{Kind: "session-operation", SessionID: session.ID, Result: "session-archive: " + run.Leftovers.Summary})
	}
	return run, nil
}

// addProject adds a folder as a project of this host. A folder in a linked
// worktree is added at the same place in the main checkout, so the project
// holds that folder in every worktree. A folder already added answers with
// its project, unchanged, and created false.
// The person waits on an add, so it may take longer than a discovery pass.
var projectAddGitTimeout = 30 * time.Second

func (d *Daemon) addProject(ctx context.Context, path, title string) (projectresolve.CatalogProject, bool, error) {
	d.projectWrites.Lock()
	defer d.projectWrites.Unlock()
	plan, err := d.planProjectAdd(ctx, path, title)
	if err != nil {
		return projectresolve.CatalogProject{}, false, err
	}
	if existing := plan.existing(); existing != nil {
		return *projectresolve.AddedCatalogProject(*existing, plan.inRepository), false, nil
	}
	return d.recordProjectAdd(plan)
}

// projectAddPlan is the record adding a folder would write, and the
// implicit project whose lead and archive state it takes over.
type projectAddPlan struct {
	record       registry.ProjectRecord
	supersedes   string
	inRepository bool
	records      []registry.ProjectRecord
}

// existing is the project already added at the planned folder.
func (p projectAddPlan) existing() *registry.ProjectRecord {
	for index := range p.records {
		if p.records[index].Added && p.records[index].WorkspaceRoot == p.record.WorkspaceRoot {
			return &p.records[index]
		}
	}
	return nil
}

func (d *Daemon) planProjectAdd(ctx context.Context, path, title string) (projectAddPlan, error) {
	path, err := workspace.NormalizeCWD(path)
	if err != nil || path == "" {
		return projectAddPlan{}, fmt.Errorf("a folder path is required")
	}
	if info, err := os.Stat(path); err != nil || !info.IsDir() {
		return projectAddPlan{}, &folderNotFoundError{path: path, host: d.hostIdentity().Name}
	}
	if path, err = projectresolve.CanonicalCatalogPath(path); err != nil {
		return projectAddPlan{}, err
	}
	plan := projectAddPlan{record: registry.ProjectRecord{ID: "p-" + uuid.NewString(), WorkspaceRoot: path, Title: strings.TrimSpace(title), CreatedAt: time.Now().UTC()}}
	if len(plan.record.Title) > projectTitleLimit {
		return projectAddPlan{}, fmt.Errorf("a project name is 1 to %d characters", projectTitleLimit)
	}
	repository, notRepository, err := projectresolve.ResolveCatalogRepository(ctx, path, nil, projectAddGitTimeout)
	plan.inRepository = err == nil
	if !plan.inRepository && !notRepository {
		return projectAddPlan{}, fmt.Errorf("read repository for %s: %w", path, err)
	}
	if plan.inRepository {
		if err := d.rememberRepositoryKey(&repository); err != nil {
			return projectAddPlan{}, err
		}
	}
	if plan.records, err = d.Registry.ListProjects(); err != nil {
		return projectAddPlan{}, err
	}
	// A worktree project, or a folder inside one, splits off part of its
	// repository's project and takes over nothing.
	switch {
	case plan.inRepository && repository.LinkedWorktreeRoot(path):
		plan.record.Worktree = true
	case plan.inRepository && !insideWorktreeProject(plan.records, path):
		plan.record.WorkspaceRoot = repository.Translate(path)
		if plan.record.Key = repository.Key(plan.record.WorkspaceRoot); plan.record.Key != "" {
			plan.record.Repository, _ = json.Marshal(repository.Repository)
		}
		plan.supersedes = implicitProjectID(repository, plan.record.WorkspaceRoot)
	}
	if plan.record.Title == "" {
		plan.record.Title = filepath.Base(plan.record.WorkspaceRoot)
	}
	if id, kept, err := d.keptProjectID(plan.records, plan.record.WorkspaceRoot); err != nil {
		return projectAddPlan{}, err
	} else if kept {
		plan.record.ID = id
	}
	return plan, nil
}

func (d *Daemon) recordProjectAdd(plan projectAddPlan) (projectresolve.CatalogProject, bool, error) {
	outcome, err := d.Registry.AddProject(plan.record, plan.supersedes)
	var taken *registry.WorkspaceTakenError
	if errors.As(err, &taken) {
		records, listErr := d.Registry.ListProjects()
		if listErr != nil {
			return projectresolve.CatalogProject{}, false, listErr
		}
		for _, existing := range records {
			if existing.ID == taken.ProjectID {
				return *projectresolve.AddedCatalogProject(existing, plan.inRepository), false, nil
			}
		}
		return projectresolve.CatalogProject{}, false, taken
	}
	if err != nil {
		return projectresolve.CatalogProject{}, false, err
	}
	d.projectMovesApplied([]registry.ProjectMoveOutcome{outcome})
	d.requestCatalogDiscovery()
	return *projectresolve.AddedCatalogProject(plan.record, plan.inRepository), true, nil
}

func insideWorktreeProject(records []registry.ProjectRecord, path string) bool {
	return projectresolve.WorktreeProjectHolding(records, path) != nil
}

// keptProjectID is the id of a project removed from root that still keeps
// something under it: its ledger, or this host's lead set for that folder.
// Adding the folder again takes that id back, so the project returns with
// both.
func (d *Daemon) keptProjectID(records []registry.ProjectRecord, root string) (string, bool, error) {
	if id, kept, err := d.Registry.RemovedProjectLedger(root); err != nil || kept {
		return id, kept, err
	}
	coordinators, err := d.Registry.LocalCoordinators()
	if err != nil {
		return "", false, err
	}
	for _, spec := range coordinators {
		if spec.ProjectRoot == root && strings.HasPrefix(spec.ProjectID, "p-") && !slices.ContainsFunc(records, func(record registry.ProjectRecord) bool { return record.ID == spec.ProjectID }) {
			return spec.ProjectID, true, nil
		}
	}
	return "", false, nil
}

func (d *Daemon) rememberRepositoryKey(repository *projectresolve.CatalogRepository) error {
	remembered, err := d.Registry.RememberedRepositoryKeys()
	if err != nil {
		return err
	}
	repository.RememberKey(remembered)
	return nil
}

// implicitProjectID is the project a repository's main checkout has when no
// added project claims it.
func implicitProjectID(repository projectresolve.CatalogRepository, root string) string {
	if repository.MainRoot != root {
		return ""
	}
	if key := repository.Key(root); key != "" {
		return key
	}
	return projectresolve.CatalogImplicitProjectID(root)
}

// folderNotFoundError refuses to add a folder its host does not have.
type folderNotFoundError struct {
	path string
	host string
}

func (e *folderNotFoundError) Error() string {
	return fmt.Sprintf("%s is not a folder on %s", e.path, e.host)
}

// refreshProjectRepositories keeps each added project's key current with its
// repository's remote. A folder whose remote is gone keeps the last key it
// had, so its project and what it holds stay where they are.
func (d *Daemon) refreshProjectRepositories(ctx context.Context, records []registry.ProjectRecord, now time.Time) {
	for index := range records {
		record := &records[index]
		if !record.Added || record.Worktree || record.Joined || insideWorktreeProject(records, record.WorkspaceRoot) {
			continue
		}
		key, repository, ok := d.catalogIdentities.RootRepository(ctx, record.WorkspaceRoot, now)
		if !ok || key == "" {
			continue
		}
		d.observeRepositoryKey(record.WorkspaceRoot, key, d.catalogIdentities.RootHistory(record.WorkspaceRoot).RootCommitList())
		if key == record.Key && bytes.Equal(repository, record.Repository) {
			continue
		}
		outcome, err := d.Registry.SetProjectRepository(record.ID, key, repository)
		if errors.Is(err, sql.ErrNoRows) {
			continue
		} else if err != nil {
			d.log.Printf("project %s repository: %s", record.WorkspaceRoot, err)
			continue
		}
		d.projectMovesApplied([]registry.ProjectMoveOutcome{outcome})
		if outcome.Refused == nil {
			record.Key, record.Repository = key, repository
		}
	}
}

// refreshLeadRepositories observes the remote of each lead's folder that is
// a repository's main checkout no added project holds, so a lead set there
// follows the folder's first, changed and removed remote even before any
// session runs in it.
func (d *Daemon) refreshLeadRepositories(ctx context.Context, records []registry.ProjectRecord, now time.Time) {
	coordinators, err := d.Registry.LocalCoordinators()
	if err != nil {
		d.log.Printf("lead folders' remotes: %s", err)
		return
	}
	for _, spec := range coordinators {
		root := spec.ProjectRoot
		if root == "" || slices.ContainsFunc(records, func(record registry.ProjectRecord) bool { return record.Added && record.WorkspaceRoot == root }) {
			continue
		}
		if spec.ProjectID != projectresolve.CatalogImplicitProjectID(root) && !hosts.ProjectKey(spec.ProjectID) {
			continue
		}
		key, history, ok := d.catalogIdentities.LeadRootKey(ctx, root, now)
		if !ok || key == "" || history == nil || history.MainRoot != root {
			continue
		}
		d.observeRepositoryKey(root, key, history.RootCommits)
	}
}
