package daemon

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"sort"
	"time"

	"github.com/zm2231/agenthail/internal/dashconfig"
	"github.com/zm2231/agenthail/internal/projectresolve"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/signin"
	"github.com/zm2231/agenthail/internal/surface"
)

func (d *Daemon) dashboardQueueItem(item registry.QueueRow, namer senderNamer) dashboardQueue {
	return dashboardQueue{TurnOptions: item.TurnOptions, ID: item.ID, SessionID: d.publicSessionID(item.SessionID), SourceSessionID: d.publicSessionID(item.SourceSessionID), Target: d.resolveDisplay(item.SessionID), Message: item.Message, Shown: surface.ShownMessage(item.SourceSessionID, item.Message), Model: item.Model, Status: item.Status, Attempts: item.Attempts, LastError: item.LastError, QueuedAt: item.QueuedAt, HeldBy: item.HeldBy, Historical: item.Historical, Evidence: item.Evidence, Operation: item.Operation, BusyDelivery: item.BusyDelivery, Attachments: attachmentViews(item.Uploads), Author: item.Author, AskID: item.AskID, SenderNames: namer.names(item.SourceSessionID)}
}

func (d *Daemon) dashboardState(ctx context.Context, pageRequest ...registry.CatalogPageRequest) (dashboardState, error) {
	eventCursor := uint64(0)
	if d.events != nil {
		eventCursor = d.events.cursor()
	}
	config, err := dashconfig.Load()
	if err != nil {
		return dashboardState{}, fmt.Errorf("load dashboard config: %w", err)
	}
	var catalogSnapshot registry.CatalogSnapshot
	var page *registry.CatalogPage
	var mirrorRetired registry.CatalogMirrorRetired
	if len(pageRequest) > 0 {
		request := pageRequest[0]
		loaded, err := d.Registry.CatalogSnapshotPage(request)
		if err != nil {
			return dashboardState{}, fmt.Errorf("read catalog page: %w", err)
		}
		catalogSnapshot = loaded.CatalogSnapshot
		page = &loaded
	} else if catalogMirror(ctx) {
		catalogSnapshot, mirrorRetired, err = d.Registry.CatalogMirrorSnapshot(mirrorRetiredAfter(ctx))
		if err != nil {
			return dashboardState{}, fmt.Errorf("read catalog state: %w", err)
		}
	} else {
		catalogSnapshot, err = d.Registry.CatalogSnapshot()
		if err != nil {
			return dashboardState{}, fmt.Errorf("read catalog state: %w", err)
		}
	}
	if err := overviewPart(ctx, "catalog"); err != nil {
		return dashboardState{}, err
	}
	now := time.Now()
	counts, err := d.Registry.QueueCounts()
	if err != nil {
		return dashboardState{}, fmt.Errorf("read queue counts: %w", err)
	}
	limits, err := d.limitResumeRows()
	if err != nil {
		return dashboardState{}, fmt.Errorf("read usage-limit stops: %w", err)
	}
	aliases, err := d.Registry.ListAliases()
	if err != nil {
		return dashboardState{}, fmt.Errorf("read aliases: %w", err)
	}
	aliasByID := make(map[string]string, len(aliases))
	for _, alias := range aliases {
		aliasByID[alias.SessionID] = alias.Name
	}
	queue, err := d.Registry.ListQueue(false, d.adapters())
	if err != nil {
		return dashboardState{}, fmt.Errorf("read queue: %w", err)
	}
	channels, err := d.Registry.ListChannels()
	if err != nil {
		return dashboardState{}, fmt.Errorf("read channels: %w", err)
	}
	routes, err := d.Registry.ListRoutes()
	if err != nil {
		return dashboardState{}, fmt.Errorf("read relays: %w", err)
	}
	history, err := d.Registry.ListHistory(50, "")
	if err != nil {
		return dashboardState{}, fmt.Errorf("read delivery history: %w", err)
	}
	rekeyed, err := d.Registry.SessionRekeys()
	if err != nil {
		return dashboardState{}, fmt.Errorf("read session rekeys: %w", err)
	}
	if err := overviewPart(ctx, "queue, channels and history"); err != nil {
		return dashboardState{}, err
	}
	view, err := d.loadCatalogViewState()
	if err != nil {
		return dashboardState{}, err
	}
	if err := overviewPart(ctx, "catalog view"); err != nil {
		return dashboardState{}, err
	}
	projectRecords, err := d.Registry.ListProjects()
	if err != nil {
		return dashboardState{}, fmt.Errorf("read projects: %w", err)
	}
	coordinators, err := d.Registry.LocalCoordinators()
	if err != nil {
		return dashboardState{}, fmt.Errorf("read coordinators: %w", err)
	}
	person, err := d.person()
	if err != nil {
		return dashboardState{}, fmt.Errorf("read the person's name: %w", err)
	}
	state := dashboardState{UpdatedAt: now.UTC(), EventCursor: eventCursor, HostEpoch: catalogSnapshot.HostEpoch, CatalogSeq: catalogSnapshot.CatalogSeq, Daemon: map[string]any{"running": true, "pid": os.Getpid(), "host": d.localHost(), "hosts": d.hostSummaries()}, Surfaces: make([]dashboardSurface, 0, len(d.Surfaces)), Sessions: []dashboardSession{}, Queue: make([]dashboardQueue, 0, len(queue)), Channels: make([]dashboardChannel, 0, len(channels)), Relays: make([]dashboardRelay, 0, len(routes)), History: make([]dashboardHistory, 0, len(history)), CodexRecentHours: config.CodexRecentHours, BusyDelivery: string(config.BusyDelivery), Signin: make([]signin.Status, 0, len(signin.Consumers)), Rekeyed: rekeyed, Person: person}
	if browser := d.browserStatus(); browser != nil {
		state.Daemon["browser"] = browser
	}
	if catalogMirror(ctx) && page == nil {
		state.RetiredClock, state.RetiredIDs = &mirrorRetired.Clock, mirrorRetired.IDs
		if state.MovedSessions, err = d.Registry.MovedOutSessions(); err != nil {
			return dashboardState{}, fmt.Errorf("read moved sessions: %w", err)
		}
		if state.ClaudePool, err = d.Registry.ClaudePool(); err != nil {
			return dashboardState{}, fmt.Errorf("read the Claude pool: %w", err)
		}
	}
	for _, consumer := range signin.Consumers {
		state.Signin = append(state.Signin, d.signinConsumer(consumer))
	}
	state.Coordinators = make([]registry.CoordinatorEntry, 0, len(coordinators))
	for _, spec := range coordinators {
		state.Coordinators = append(state.Coordinators, spec.Entry())
	}
	state.OwnDecisionsRev, state.DecisionsRev = d.decisions.current()
	if state.ProjectLinks, err = d.sharedProjectLinks(); err != nil {
		return dashboardState{}, fmt.Errorf("read project links: %w", err)
	}
	if state.ProjectMoves, err = d.sharedProjectMoves(); err != nil {
		return dashboardState{}, fmt.Errorf("read project moves: %w", err)
	}
	if state.ProjectMoveRefusals, err = d.Registry.OwnProjectMoveRefusals(); err != nil {
		return dashboardState{}, fmt.Errorf("read refused project moves: %w", err)
	}
	settings, err := d.Registry.ProjectSettings()
	if err != nil {
		return dashboardState{}, fmt.Errorf("read project settings: %w", err)
	}
	state.ProjectSettings = sharedProjectSettings(settings)
	if state.AgentRoles, err = d.Registry.AgentRoles(); err != nil {
		return dashboardState{}, fmt.Errorf("read agent roles: %w", err)
	}
	if state.AgentRoleAssignments, err = d.Registry.AgentRoleAssignments(); err != nil {
		return dashboardState{}, fmt.Errorf("read agent role assignments: %w", err)
	}
	if state.TileOrder, err = d.Registry.TileOrder(); err != nil {
		return dashboardState{}, fmt.Errorf("read the tile order: %w", err)
	}
	if page != nil {
		state.catalogPageApplied = true
		state.catalogPageFilter = pageRequest[0].Scope + "\x00" + pageRequest[0].ProjectID + "\x00" + pageRequest[0].Query + "\x00" + pageRequest[0].ParentID
		state.catalogPageOffset = page.Offset
		state.catalogPageLimit = page.Limit
		state.catalogPageHasMore = page.HasMore
		state.UpdatedAt = pageRequest[0].Now.UTC()
	}
	namer := d.queueSenderNamer(queue)
	for _, item := range queue {
		state.Queue = append(state.Queue, d.dashboardQueueItem(item, namer))
	}
	for _, channel := range channels {
		members := make([]string, 0, len(channel.Members))
		memberDetails := make([]dashboardChannelMember, 0, len(channel.Members))
		for _, member := range channel.Members {
			display := d.resolveDisplay(member)
			members = append(members, display)
			memberDetails = append(memberDetails, dashboardChannelMember{ID: member, Display: display})
		}
		state.Channels = append(state.Channels, dashboardChannel{Name: channel.Name, Members: members, MemberDetails: memberDetails})
	}
	for _, route := range routes {
		state.Relays = append(state.Relays, dashboardRelay{ID: route.ID, From: d.resolveDisplay(route.FromSession), To: d.resolveDisplay(route.ToSession), Pattern: route.Pattern, Handoff: route.Handoff, EventCursor: route.EventCursor, PendingCount: route.PendingCount, LastError: route.LastError, State: route.State, Once: route.Once, Active: route.Active, Paused: route.Paused, PausedAt: route.PausedAt, FireCount: route.FireCount, LastFiredAt: route.LastFiredAt})
	}
	for _, entry := range history {
		state.History = append(state.History, d.dashboardHistoryEntry(entry))
	}
	catalogSurface := make(map[surface.SurfaceKind]registry.CatalogSurfaceState, len(catalogSnapshot.Surfaces))
	for _, record := range catalogSnapshot.Surfaces {
		catalogSurface[record.Surface] = record
	}
	for _, adapter := range d.Surfaces {
		if !surface.Listed(adapter) {
			continue
		}
		entry := dashboardSurface{Name: string(adapter.Name()), Label: surfaceLabel(adapter), Connected: false, Health: "unknown", Capabilities: adapter.Capabilities()}
		if record, found := catalogSurface[adapter.Name()]; found {
			entry.Health = record.Health
			entry.HealthDetail = record.Detail
			entry.Connected = record.Health == "healthy"
		}
		if observed, found := d.observedSurfaceHealth(adapter.Name()); found {
			entry.Health = observed.Health
			entry.HealthDetail = observed.HealthDetail
			entry.Runtime = observed.Runtime
			entry.RepairAction = observed.RepairAction
			entry.RepairLabel = observed.RepairLabel
		}
		state.Surfaces = append(state.Surfaces, entry)
	}
	catalogSessions := map[string]registry.CatalogSessionState{}
	sessions := make([]surface.Session, 0, len(catalogSnapshot.Sessions))
	mirror := catalogMirror(ctx)
	unlisted := make([]registry.CatalogRetiredProject, 0, len(catalogSnapshot.RetiredProjects))
	unlisted = append(unlisted, catalogSnapshot.RetiredProjects...)
	for _, record := range catalogSnapshot.Sessions {
		if !mirror && (catalogSnapshot.Listing.Hidden[record.Session.ID] || page == nil && catalogSnapshot.Listing.Retired[record.Session.ID]) {
			if record.HostID == "" {
				unlisted = append(unlisted, registry.CatalogRetiredProject{Project: record.Project, Sessions: []string{record.Session.ID}})
			}
			continue
		}
		catalogSessions[record.Session.ID] = record
		sessions = append(sessions, record.Session)
	}
	if page == nil && len(catalogSnapshot.Sessions) == 0 && len(catalogSnapshot.Surfaces) == 0 {
		var err error
		sessions, err = d.Registry.ListSessions(0)
		if err != nil {
			return dashboardState{}, fmt.Errorf("read session catalog: %w", err)
		}
	}
	if err := overviewPart(ctx, "settings, projects and surfaces"); err != nil {
		return dashboardState{}, err
	}
	leads, err := d.Registry.LocalLeadSessions()
	if err != nil {
		return dashboardState{}, fmt.Errorf("read project leads: %w", err)
	}
	starters, err := d.Registry.AgentStarters()
	if err != nil {
		return dashboardState{}, fmt.Errorf("read who started each session: %w", err)
	}
	taskChildren, err := d.Registry.TaskChildren()
	if err != nil {
		return dashboardState{}, fmt.Errorf("read which sessions are tasks: %w", err)
	}
	works, err := d.Registry.SessionWork()
	if err != nil {
		return dashboardState{}, fmt.Errorf("read session worktrees: %w", err)
	}
	launches, err := d.Registry.SessionLaunchesAll()
	if err != nil {
		return dashboardState{}, fmt.Errorf("read session launches: %w", err)
	}
	sessionPRs, err := d.Registry.SessionPRs()
	if err != nil {
		return dashboardState{}, fmt.Errorf("read session pull requests: %w", err)
	}
	moves, err := d.Registry.UnfinishedMovesOut()
	if err != nil {
		return dashboardState{}, fmt.Errorf("read unfinished moves: %w", err)
	}
	local := make([]int, 0, len(sessions))
	for _, session := range sessions {
		if record, found := catalogSessions[session.ID]; found && record.HostID != "" {
			var mirrored dashboardSession
			if json.Unmarshal([]byte(record.ProjectionFingerprint), &mirrored) != nil {
				continue
			}
			mirrored.Ended, mirrored.ObservedAt, mirrored.RegisteredAt = record.Session.Ended, record.ObservedAt, record.RegisteredAt
			mirrored.Freshness = &record.Freshness
			mirrored.Listed = catalogSnapshot.Listing.Current(session.ID)
			mirrored.HiddenSubagents, mirrored.LiveHiddenSubagents = catalogSnapshot.Listing.HiddenSubagents(session.ID), catalogSnapshot.Listing.LiveHiddenSubagents(session.ID)
			mirrored.Subagents = addSubagentRollups(mirrored.ObservedSubagents, mirrored.LiveHiddenSubagents)
			state.Sessions = append(state.Sessions, mirrored)
			continue
		}
		adapter, adapterErr := d.adapters().For(&session)
		if adapterErr != nil {
			continue
		}
		identity := projectresolve.CatalogIdentity{}
		observedAt := time.Time{}
		if record, found := catalogSessions[session.ID]; found {
			_ = json.Unmarshal(record.Project, &identity.Project)
			_ = json.Unmarshal(record.Checkout, &identity.Checkout)
			observedAt = record.ObservedAt
		}
		if observedAt.IsZero() {
			observedAt = now.UTC()
		}
		_, moving := moves[session.ID]
		entry := d.catalogSessionProjection(adapter, session, identity, observedAt, aliasByID[session.ID], counts[session.ID], limits[session.ID], false, leads[session.ID], moving || d.moveHolds.has(session.ID), config, 0)
		entry.StartedBy, entry.Task = starters[session.ID], taskChildren[session.ID]
		if work, found := works[session.ID]; found {
			entry.Worktree = newWorkView(work)
		}
		entry.Launches = newLaunchViews(launches[session.ID])
		if prs := sessionPRs[session.ID]; len(prs) > 0 {
			entry.PRs = d.prs.Views(prs)
		}
		if move, found := moves[session.ID]; found {
			entry.Move = moveRow(&move)
		}
		if record, found := catalogSessions[session.ID]; found {
			entry.Freshness, entry.RegisteredAt = &record.Freshness, record.RegisteredAt
		}
		entry.QueueCount = counts[session.ID]
		if record, found := catalogSessions[session.ID]; found && record.ProjectionFingerprint != "" {
			var saved dashboardSession
			if json.Unmarshal([]byte(record.ProjectionFingerprint), &saved) == nil {
				entry.Open = saved.Open
				entry.ObservedSubagents = saved.ObservedSubagents
				entry.Current, entry.CurrentReason = saved.Current, saved.CurrentReason
				entry.Holders = saved.Holders
				entry.Activity = saved.Activity
				entry.Plan = saved.Plan
			}
		}
		entry.Listed = catalogSnapshot.Listing.Current(session.ID)
		entry.HiddenSubagents, entry.LiveHiddenSubagents = catalogSnapshot.Listing.HiddenSubagents(session.ID), catalogSnapshot.Listing.LiveHiddenSubagents(session.ID)
		entry.Subagents = addSubagentRollups(entry.ObservedSubagents, entry.LiveHiddenSubagents)
		local = append(local, len(state.Sessions))
		state.Sessions = append(state.Sessions, entry)
	}
	localRows := make([]dashboardSession, 0, len(local))
	for _, index := range local {
		localRows = append(localRows, state.Sessions[index])
	}
	d.settleArchiveActivity(localRows, view)
	for _, index := range local {
		applyCatalogView(&state.Sessions[index], view)
	}
	if err := overviewPart(ctx, "sessions"); err != nil {
		return dashboardState{}, err
	}
	sort.Slice(state.Surfaces, func(i, j int) bool { return state.Surfaces[i].Name < state.Surfaces[j].Name })
	if page == nil {
		sort.Slice(state.Sessions, func(i, j int) bool {
			if state.Sessions[i].Status == surface.StatusBusy && state.Sessions[j].Status != surface.StatusBusy {
				return true
			}
			if state.Sessions[j].Status == surface.StatusBusy && state.Sessions[i].Status != surface.StatusBusy {
				return false
			}
			return state.Sessions[i].LastActive.After(state.Sessions[j].LastActive)
		})
	}
	if page != nil {
		state.TotalSessions = page.TotalMatching
	} else {
		state.TotalSessions = len(state.Sessions)
		state.Counts = catalogScopeCounts(state.Sessions)
		coordinators, err := d.Registry.Coordinators()
		if err != nil {
			return dashboardState{}, fmt.Errorf("read coordinators: %w", err)
		}
		links, err := projectresolve.LoadProjectLinks(d.Registry)
		if err != nil {
			return dashboardState{}, fmt.Errorf("read project links: %w", err)
		}
		refusals, err := d.Registry.ProjectMoveRefusals()
		if err != nil {
			return dashboardState{}, fmt.Errorf("read refused project moves: %w", err)
		}
		keptApart := map[string]bool{}
		for _, refusal := range refusals {
			keptApart[refusal.From] = true
		}
		ledgerKeys, err := d.projectLedgerKeys()
		if err != nil {
			return dashboardState{}, fmt.Errorf("read project ledgers: %w", err)
		}
		holds := unlistedHolds{works: works, coordinators: coordinators, settings: settings, links: state.ProjectLinks, linkSet: links, ledgerKeys: ledgerKeys, board: d.boardHasActiveWork}
		held, err := holds.unlistedProjects(unlisted)
		if err != nil {
			return dashboardState{}, err
		}
		state.Projects = catalogProjects(state.Sessions, held, projectRecords, coordinators, keptApart, links, view.archive.Projects, d.localHost(), d.coordinatorHostRef, d.catalogIdentities.RootHistory, d.hearingLead)
		setProjectSettings(state.Projects, settings, d.hostNames())
		for index := range state.Projects {
			if state.Projects[index].LedgerKey, _, err = ledgerKeys.Of(state.Projects[index].ID); err != nil {
				return dashboardState{}, fmt.Errorf("read the ledger of %s: %w", state.Projects[index].ID, err)
			}
		}
		if err := d.setProjectMoveRefusals(state.Projects); err != nil {
			return dashboardState{}, err
		}
	}
	if err := d.addLeadReplacements(&state); err != nil {
		return dashboardState{}, err
	}
	if err := overviewPart(ctx, "project list"); err != nil {
		return dashboardState{}, err
	}
	return state, nil
}
