package daemon

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
)

const (
	dashboardRefreshBudget = 18 * time.Second
	dashboardStaleWait     = 2 * time.Second
	savedOverviewLife      = 5 * time.Minute
)

const slowFirstOverview = time.Second

var dashboardStateCacheTTL = 30 * time.Second

func (d *Daemon) dashboardStateCached(dashboard *dashboardServer, w http.ResponseWriter, r *http.Request) {
	if r.URL.Query().Has("scope") {
		d.sessionViewHandler(w, r)
		return
	}
	if r.Method != http.MethodGet {
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "method not allowed")
		return
	}
	if r.URL.Query().Get("sessions") == "none" && !catalogMirror(r.Context()) {
		d.snapshotBaseHandler(dashboard, w, r)
		return
	}
	page, pageErr := catalogPageRequestFromHTTP(r)
	if pageErr != nil {
		code := "invalid_catalog_page"
		if strings.Contains(pageErr.Error(), "cursor") {
			code = "invalid_cursor"
		}
		writeAPIError(w, http.StatusBadRequest, code, pageErr.Error())
		return
	}
	if page == nil && !catalogMirror(r.Context()) {
		state, tag, err := d.cachedDashboardState(r.Context(), dashboard, r.URL.Query().Get("fresh") == "1")
		if err != nil {
			writeAPIError(w, http.StatusInternalServerError, "internal_error", err.Error())
			return
		}
		if r.URL.RawQuery == "" && tag != "" {
			w.Header().Set("ETag", tag)
			if r.Header.Get("If-None-Match") == tag {
				w.Header().Set("Cache-Control", "no-store")
				w.WriteHeader(http.StatusNotModified)
				return
			}
		}
		d.writeDashboardSnapshot(w, r, state)
		return
	}
	refreshCtx, cancel := context.WithTimeout(d.withMirrorRetiredAfter(r), dashboardRefreshBudget)
	defer cancel()
	var state dashboardState
	var err error
	if page == nil {
		state, err = d.dashboardState(refreshCtx)
	} else {
		state, err = d.dashboardState(refreshCtx, *page)
	}
	if err != nil {
		writeAPIError(w, http.StatusInternalServerError, "internal_error", err.Error())
		return
	}
	d.writeDashboardSnapshot(w, r, state)
}

// A request waits for a rebuild that covers the catalog and version it saw,
// and for a fresh one, a rebuild that started after it asked. Once a state
// has been built it waits at most dashboardStaleWait, then gets the last
// state marked stale and untagged, as it does when the rebuild fails. The
// overview saved before a restart is given at once instead, unless the request
// is fresh or that overview was built more than savedOverviewLife ago; once a
// rebuild replaces it, an event has the apps read again.
func (d *Daemon) cachedDashboardState(ctx context.Context, dashboard *dashboardServer, fresh bool) (dashboardState, string, error) {
	hostEpoch, catalogSeq, catalogErr := d.Registry.CatalogState()
	now := time.Now()
	dashboard.stateMu.Lock()
	version := dashboard.stateVersion.Load()
	current := catalogErr == nil && !dashboard.restored && dashboard.cachedVersion == version && dashboard.state.HostEpoch == hostEpoch && dashboard.state.CatalogSeq == catalogSeq && !dashboard.stateAt.IsZero()
	if current && !fresh && now.Sub(dashboard.stateAt) < dashboardStateCacheTTL {
		state, tag := dashboard.state, dashboardSnapshotTag(dashboard.state, dashboard.cachedVersion, dashboard.stateAt)
		dashboard.stateMu.Unlock()
		return state, tag, nil
	}
	previous, previousAt, hadPrevious := dashboard.state, dashboard.stateAt, !dashboard.stateAt.IsZero()
	staleWait := dashboardStaleWait
	if dashboard.restored {
		dashboard.rereadOwed = true
		if age := now.Sub(previous.UpdatedAt); !fresh && age >= 0 && age < savedOverviewLife {
			staleWait = 0
		}
	}
	dashboard.stateMu.Unlock()
	var built taggedDashboardState
	var err error
	switch {
	case catalogErr != nil && hadPrevious:
		err = catalogErr
	default:
		want := dashboardBuildKey{epoch: hostEpoch, seq: catalogSeq, version: version}
		switch {
		case fresh:
			want.after = now
		case current:
			want.after = previousAt.Add(dashboardStateCacheTTL)
		}
		waitCtx, cancel := ctx, context.CancelFunc(func() {})
		if hadPrevious {
			waitCtx, cancel = context.WithTimeout(ctx, staleWait)
		}
		built, err = d.awaitDashboardBuild(waitCtx, dashboard, want)
		cancel()
	}
	if err == nil {
		return built.state, built.tag, nil
	}
	if !hadPrevious {
		return dashboardState{}, "", err
	}
	stale := previous
	stale.Daemon = cloneDashboardDaemon(stale.Daemon)
	stale.Daemon["stale"] = true
	stale.Daemon["refreshError"] = err.Error()
	if errors.Is(err, context.DeadlineExceeded) && ctx.Err() == nil {
		stale.Daemon["refreshError"] = "Agenthail is still bringing this view up to date."
	}
	return stale, "", nil
}

func (d *Daemon) awaitDashboardBuild(ctx context.Context, dashboard *dashboardServer, want dashboardBuildKey) (taggedDashboardState, error) {
	return dashboard.builds.await(ctx, want, func() dashboardBuildKey {
		epoch, seq, _ := d.Registry.CatalogState()
		return dashboardBuildKey{epoch: epoch, seq: seq, version: dashboard.stateVersion.Load(), after: time.Now()}
	}, func(key dashboardBuildKey) (taggedDashboardState, error) {
		return d.rebuildDashboardState(dashboard.lifetime(), dashboard, key.version)
	})
}

// dashboardBuildKey is the catalog position and dashboard version a rebuild
// read when it started, or a request saw when it asked; after is when the
// rebuild started, or for a request whose state only aged out, when it did,
// so every request for one expiry shares one rebuild. A request that could not
// read the catalog position, and has no state to fall back on, takes any
// rebuild.
type dashboardBuildKey struct {
	epoch        string
	seq, version uint64
	after        time.Time
}

func (k dashboardBuildKey) covers(want dashboardBuildKey) bool {
	return (want.epoch == "" || k.epoch == want.epoch) && k.seq >= want.seq && k.version >= want.version && !k.after.Before(want.after)
}

// dashboardBuilds runs one rebuild at a time. Requests share the running
// rebuild when it covers what they saw, and otherwise the single rebuild that
// follows it.
type dashboardBuilds struct {
	mu      sync.Mutex
	round   uint64
	running bool
	key     dashboardBuildKey
	again   bool
	built   bool
	builtAt dashboardBuildKey
	result  taggedDashboardState
	failed  uint64
	err     error
	done    chan struct{}
	work    workGroup
}

func (b *dashboardBuilds) stop() {
	b.work.stop()
}

func (b *dashboardBuilds) await(ctx context.Context, want dashboardBuildKey, key func() dashboardBuildKey, build func(dashboardBuildKey) (taggedDashboardState, error)) (taggedDashboardState, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	var waiting uint64
	for {
		if b.built && b.builtAt.covers(want) {
			return b.result, nil
		}
		if waiting != 0 && b.failed >= waiting {
			return taggedDashboardState{}, b.err
		}
		switch {
		case !b.running:
			if !b.startLocked(key, build) {
				return taggedDashboardState{}, errDaemonStopping
			}
			waiting = b.round
		case b.key.covers(want):
			waiting = b.round
		default:
			b.again = true
			waiting = b.round + 1
		}
		done := b.done
		b.mu.Unlock()
		select {
		case <-done:
		case <-ctx.Done():
			b.mu.Lock()
			return taggedDashboardState{}, ctx.Err()
		}
		b.mu.Lock()
	}
}

func (b *dashboardBuilds) startLocked(key func() dashboardBuildKey, build func(dashboardBuildKey) (taggedDashboardState, error)) bool {
	if !b.work.start() {
		return false
	}
	b.round++
	b.running, b.again, b.key = true, false, key()
	if b.done == nil {
		b.done = make(chan struct{})
	}
	round, started := b.round, b.key
	go func() {
		defer b.work.done()
		result, err := build(started)
		b.mu.Lock()
		defer b.mu.Unlock()
		if err == nil {
			b.built, b.builtAt, b.result = true, started, result
		} else {
			b.failed, b.err = round, err
		}
		close(b.done)
		b.done = make(chan struct{})
		if !b.again || !b.startLocked(key, build) {
			b.running = false
		}
	}()
	return true
}

type taggedDashboardState struct {
	state dashboardState
	tag   string
}

func (d *Daemon) rebuildDashboardState(ctx context.Context, dashboard *dashboardServer, version uint64) (taggedDashboardState, error) {
	refreshCtx, cancel := context.WithTimeout(ctx, dashboardRefreshBudget)
	defer cancel()
	timedCtx, timing := timedOverview(refreshCtx)
	began := time.Now()
	state, err := d.dashboardState(timedCtx)
	builtAt := time.Now()
	if took := builtAt.Sub(began); took >= slowFirstOverview && !dashboard.timed.Swap(true) {
		d.log.Printf("the first overview build took %s: %s", took.Round(time.Millisecond), timing)
	}
	if err != nil {
		return taggedDashboardState{}, err
	}
	dashboard.timed.Store(true)
	if dashboard.adopt(state, version, builtAt) {
		d.announceEvent("state.changed", "", map[string]string{"source": "first-overview"})
	}
	return taggedDashboardState{state: state, tag: dashboardSnapshotTag(state, version, builtAt)}, nil
}

func (d *dashboardServer) adopt(state dashboardState, version uint64, builtAt time.Time) (rereadOwed bool) {
	d.stateMu.Lock()
	defer d.stateMu.Unlock()
	if !supersedes(d, state, version) {
		return false
	}
	rereadOwed = d.rereadOwed
	d.state, d.stateAt, d.cachedVersion = state, builtAt, version
	d.restored, d.rereadOwed = false, false
	return rereadOwed
}

// A build that finishes after a newer one must not replace it.
func supersedes(dashboard *dashboardServer, state dashboardState, version uint64) bool {
	stored := dashboard.state
	if dashboard.stateAt.IsZero() || dashboard.restored || stored.HostEpoch != state.HostEpoch {
		return true
	}
	if version != dashboard.cachedVersion {
		return version > dashboard.cachedVersion
	}
	return state.CatalogSeq >= stored.CatalogSeq
}

func dashboardSnapshotTag(state dashboardState, version uint64, builtAt time.Time) string {
	return fmt.Sprintf(`"%s-%d-%d-%d"`, state.HostEpoch, state.CatalogSeq, version, builtAt.UnixNano())
}

func presentDashboardSessions(presenter rowPresenter, state dashboardState, mirror bool) dashboardState {
	state.Sessions = append([]dashboardSession{}, state.Sessions...)
	if mirror {
		for i := range state.Sessions {
			presenter.settleNeed(&state.Sessions[i])
		}
		return state
	}
	for i := range state.Sessions {
		presenter.present(&state.Sessions[i], localSessionID(state.Sessions[i].ID))
	}
	if state.Counts != nil {
		state.Counts = catalogScopeCounts(state.Sessions)
	}
	return state
}

func (d *Daemon) writeDashboardSnapshot(w http.ResponseWriter, r *http.Request, state dashboardState) {
	if !state.presented || catalogMirror(r.Context()) {
		presenter, err := d.settledRowPresenter(r.Context(), time.Now())
		if err != nil {
			writeAPIError(w, http.StatusInternalServerError, "registry_error", err.Error())
			return
		}
		state = presentDashboardSessions(presenter, state, catalogMirror(r.Context()))
	}
	if state.catalogPageApplied {
		if raw := r.URL.Query().Get("cursor"); raw != "" {
			decoded, err := base64.RawURLEncoding.DecodeString(raw)
			var cursor catalogPageCursor
			if err != nil || json.Unmarshal(decoded, &cursor) != nil || cursor.Epoch != state.HostEpoch || cursor.Seq != state.CatalogSeq || cursor.Filter != state.catalogPageFilter || cursor.Offset != state.catalogPageOffset || !cursor.UpdatedAt.Equal(state.UpdatedAt) {
				writeAPIError(w, http.StatusConflict, "catalog_changed", "Reload the catalog before continuing.")
				return
			}
		}
		if state.catalogPageHasMore {
			encoded, _ := json.Marshal(catalogPageCursor{Epoch: state.HostEpoch, Seq: state.CatalogSeq, UpdatedAt: state.UpdatedAt, Offset: state.catalogPageOffset + state.catalogPageLimit, Filter: state.catalogPageFilter})
			state.NextCursor = base64.RawURLEncoding.EncodeToString(encoded)
		}
		writeDashboardJSON(w, http.StatusOK, state)
		return
	}
	scope := r.URL.Query().Get("scope")
	if !validCatalogScope(scope) {
		writeAPIError(w, http.StatusBadRequest, "invalid_scope", "Use running, current, recent, all, or archived.")
		return
	}
	projectID, query := r.URL.Query().Get("projectId"), strings.ToLower(strings.TrimSpace(r.URL.Query().Get("q")))
	rows := make([]dashboardSession, 0, len(state.Sessions))
	for _, row := range state.Sessions {
		if scope != "" && !catalogScopeMatches(scope, row) {
			continue
		}
		if projectID != "" && (row.Project == nil || row.Project.ID != projectID) {
			continue
		}
		if query != "" && !strings.Contains(strings.ToLower(row.Name+" "+row.Cwd+" "+row.Alias), query) {
			continue
		}
		rows = append(rows, row)
	}
	state.Sessions = rows
	state.TotalSessions = len(rows)
	if rawLimit := r.URL.Query().Get("limit"); rawLimit != "" {
		limit, err := strconv.Atoi(rawLimit)
		if err != nil || limit < 1 || limit > 200 {
			writeAPIError(w, http.StatusBadRequest, "invalid_limit", "Use a limit between 1 and 200.")
			return
		}
		filter := scope + "\x00" + projectID + "\x00" + query
		offset := 0
		if raw := r.URL.Query().Get("cursor"); raw != "" {
			decoded, err := base64.RawURLEncoding.DecodeString(raw)
			var cursor catalogPageCursor
			if err != nil || json.Unmarshal(decoded, &cursor) != nil || cursor.Offset < 0 || cursor.Filter != filter {
				writeAPIError(w, http.StatusBadRequest, "invalid_cursor", "The catalog page cursor is invalid.")
				return
			}
			if cursor.Epoch != state.HostEpoch || cursor.Seq != state.CatalogSeq {
				writeAPIError(w, http.StatusConflict, "catalog_changed", "Reload the catalog before continuing.")
				return
			}
			offset = cursor.Offset
		}
		if offset > len(rows) {
			writeAPIError(w, http.StatusBadRequest, "invalid_cursor", "The catalog page cursor is invalid.")
			return
		}
		end := min(len(rows), offset+limit)
		state.Sessions = rows[offset:end]
		if end < len(rows) {
			encoded, _ := json.Marshal(catalogPageCursor{Epoch: state.HostEpoch, Seq: state.CatalogSeq, UpdatedAt: state.UpdatedAt, Offset: end, Filter: filter})
			state.NextCursor = base64.RawURLEncoding.EncodeToString(encoded)
		}
	} else if r.URL.Query().Get("cursor") != "" {
		writeAPIError(w, http.StatusBadRequest, "invalid_cursor", "A page cursor requires a limit.")
		return
	}
	writeDashboardJSON(w, http.StatusOK, state)
}

type catalogPageCursor struct {
	Epoch     string    `json:"epoch"`
	Seq       uint64    `json:"seq"`
	UpdatedAt time.Time `json:"updatedAt"`
	Offset    int       `json:"offset"`
	Filter    string    `json:"filter"`
}

func catalogPageRequestFromHTTP(r *http.Request) (*registry.CatalogPageRequest, error) {
	rawLimit := r.URL.Query().Get("limit")
	if rawLimit == "" {
		if r.URL.Query().Get("cursor") != "" {
			return nil, fmt.Errorf("a page cursor requires a limit")
		}
		return nil, nil
	}
	limit, err := strconv.Atoi(rawLimit)
	if err != nil || limit < 1 || limit > 200 {
		return nil, fmt.Errorf("use a limit between 1 and 200")
	}
	scope := r.URL.Query().Get("scope")
	if !validCatalogScope(scope) {
		return nil, fmt.Errorf("use running, current, recent, all, or archived")
	}
	projectID, query := r.URL.Query().Get("projectId"), strings.ToLower(strings.TrimSpace(r.URL.Query().Get("q")))
	parentID := r.URL.Query().Get("parentId")
	filter := scope + "\x00" + projectID + "\x00" + query + "\x00" + parentID
	request := &registry.CatalogPageRequest{Scope: scope, ProjectID: projectID, ParentID: parentID, Query: query, Limit: limit}
	if raw := r.URL.Query().Get("cursor"); raw != "" {
		decoded, err := base64.RawURLEncoding.DecodeString(raw)
		var cursor catalogPageCursor
		if err != nil || json.Unmarshal(decoded, &cursor) != nil || cursor.Offset < 0 || cursor.Filter != filter || cursor.UpdatedAt.IsZero() {
			return nil, fmt.Errorf("the catalog page cursor is invalid")
		}
		request.Offset = cursor.Offset
		request.Now = cursor.UpdatedAt
	} else {
		request.Now = time.Now().UTC()
	}
	return request, nil
}

func cloneDashboardDaemon(input map[string]any) map[string]any {
	output := make(map[string]any, len(input)+2)
	for key, value := range input {
		output[key] = value
	}
	return output
}
