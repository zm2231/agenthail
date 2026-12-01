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
	dashboardStateCacheTTL = 30 * time.Second
	dashboardRefreshBudget = 18 * time.Second
	dashboardStaleWait     = 2 * time.Second
)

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

// A request waits for a rebuild that starts after it asks. Once a state has
// been built it waits at most dashboardStaleWait, then gets the last state
// marked stale and untagged, as it does when the rebuild fails.
func (d *Daemon) cachedDashboardState(ctx context.Context, dashboard *dashboardServer, fresh bool) (dashboardState, string, error) {
	hostEpoch, catalogSeq, catalogErr := d.Registry.CatalogState()
	dashboard.stateMu.Lock()
	version := dashboard.stateVersion.Load()
	if catalogErr == nil && !fresh && dashboard.cachedVersion == version && dashboard.state.HostEpoch == hostEpoch && dashboard.state.CatalogSeq == catalogSeq && !dashboard.stateAt.IsZero() && time.Since(dashboard.stateAt) < dashboardStateCacheTTL {
		state, tag := dashboard.state, dashboardSnapshotTag(dashboard.state, dashboard.cachedVersion, dashboard.stateAt)
		dashboard.stateMu.Unlock()
		return state, tag, nil
	}
	previous, hadPrevious := dashboard.state, !dashboard.stateAt.IsZero()
	dashboard.stateMu.Unlock()
	var built taggedDashboardState
	var err error
	if fresh {
		built, err = d.rebuildDashboardState(ctx, dashboard, version)
	} else {
		waitCtx, cancel := ctx, context.CancelFunc(func() {})
		if hadPrevious {
			waitCtx, cancel = context.WithTimeout(ctx, dashboardStaleWait)
		}
		built, err = dashboard.builds.await(waitCtx, func() (taggedDashboardState, error) {
			return d.rebuildDashboardState(context.Background(), dashboard, dashboard.stateVersion.Load())
		})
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

// dashboardBuilds runs one rebuild at a time. A rebuild reads the catalog and
// the dashboard's version when it starts, so requests that arrive while one
// runs share the single rebuild that starts after it.
type dashboardBuilds struct {
	mu       sync.Mutex
	started  uint64
	finished uint64
	running  bool
	again    bool
	result   taggedDashboardState
	err      error
	done     chan struct{}
}

func (b *dashboardBuilds) await(ctx context.Context, build func() (taggedDashboardState, error)) (taggedDashboardState, error) {
	b.mu.Lock()
	want := b.started + 1
	if b.running {
		b.again = true
	} else {
		b.startLocked(build)
	}
	for b.finished < want {
		done := b.done
		b.mu.Unlock()
		select {
		case <-done:
		case <-ctx.Done():
			return taggedDashboardState{}, ctx.Err()
		}
		b.mu.Lock()
	}
	result, err := b.result, b.err
	b.mu.Unlock()
	return result, err
}

func (b *dashboardBuilds) startLocked(build func() (taggedDashboardState, error)) {
	b.started++
	b.running, b.again = true, false
	if b.done == nil {
		b.done = make(chan struct{})
	}
	round := b.started
	go func() {
		result, err := build()
		b.mu.Lock()
		defer b.mu.Unlock()
		b.finished, b.result, b.err = round, result, err
		close(b.done)
		b.done = make(chan struct{})
		if b.again {
			b.startLocked(build)
		} else {
			b.running = false
		}
	}()
}

type taggedDashboardState struct {
	state dashboardState
	tag   string
}

func (d *Daemon) rebuildDashboardState(ctx context.Context, dashboard *dashboardServer, version uint64) (taggedDashboardState, error) {
	refreshCtx, cancel := context.WithTimeout(context.WithoutCancel(ctx), dashboardRefreshBudget)
	defer cancel()
	state, err := d.dashboardState(refreshCtx)
	if err != nil {
		return taggedDashboardState{}, err
	}
	builtAt := time.Now()
	dashboard.stateMu.Lock()
	defer dashboard.stateMu.Unlock()
	if !supersedes(dashboard, state, version) {
		return taggedDashboardState{state: state, tag: dashboardSnapshotTag(state, version, builtAt)}, nil
	}
	dashboard.state = state
	dashboard.stateAt = builtAt
	dashboard.cachedVersion = version
	return taggedDashboardState{state: state, tag: dashboardSnapshotTag(state, version, builtAt)}, nil
}

// A build that finishes after a newer one must not replace it.
func supersedes(dashboard *dashboardServer, state dashboardState, version uint64) bool {
	stored := dashboard.state
	if dashboard.stateAt.IsZero() || stored.HostEpoch != state.HostEpoch {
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

func (d *Daemon) writeDashboardSnapshot(w http.ResponseWriter, r *http.Request, state dashboardState) {
	presenter, err := d.settledRowPresenter(r.Context(), time.Now())
	if err != nil {
		writeAPIError(w, http.StatusInternalServerError, "registry_error", err.Error())
		return
	}
	state.Sessions = append([]dashboardSession{}, state.Sessions...)
	if catalogMirror(r.Context()) {
		for i := range state.Sessions {
			presenter.settleNeed(&state.Sessions[i])
		}
	} else {
		for i := range state.Sessions {
			presenter.present(&state.Sessions[i], localSessionID(state.Sessions[i].ID))
		}
		if state.Counts != nil {
			state.Counts = catalogScopeCounts(state.Sessions)
		}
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
