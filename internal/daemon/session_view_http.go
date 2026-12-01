package daemon

import (
	"errors"
	"fmt"
	"net/http"
	"strconv"
	"strings"

	"github.com/zm2231/agenthail/internal/projectresolve"
)

var errPresentationChanged = errors.New("the catalog changed; reload the view")
var errPresentationMember = errors.New("session is outside the selected view")
var errPresentationCursor = errors.New("invalid catalog view cursor")

type sessionViewRequest struct {
	Scope    string
	Filters  SessionViewFilters
	Limit    int
	After    *sessionViewKey
	Revision string
	IDs      []string
	Members  bool
}

func parseSessionViewRequest(r *http.Request, projectHolding func(folder string) (string, error)) (sessionViewRequest, error) {
	q := r.URL.Query()
	if q.Has("cwd") {
		if q.Has("projectId") {
			return sessionViewRequest{}, fmt.Errorf("choose either cwd or projectId")
		}
		projectID, err := projectHolding(q.Get("cwd"))
		if err != nil {
			return sessionViewRequest{}, err
		}
		q.Set("projectId", projectID)
	}
	request := sessionViewRequest{Scope: q.Get("scope"), Limit: 50, Revision: q.Get("revision"), IDs: q["sessionId"], Filters: SessionViewFilters{ProjectID: q.Get("projectId"), Query: strings.ToLower(strings.TrimSpace(q.Get("q"))), Surface: q.Get("surface"), Status: q.Get("status"), Attention: q.Get("attention") == "1", SelectedID: q.Get("selectedId"), Worktree: q.Get("worktree")}}
	if request.Scope == "" || !validCatalogScope(request.Scope) {
		return request, fmt.Errorf("use running, current, recent, all, or archived")
	}
	if q.Get("parentId") != "" {
		return request, fmt.Errorf("parentId pages cannot select a scope")
	}
	if len(request.Filters.Query) > 1000 || len(request.IDs) > 200 {
		return request, fmt.Errorf("view request is too large")
	}
	if q.Has("members") && q.Get("members") != "1" {
		return request, fmt.Errorf("members must be 1")
	}
	request.Members = q.Get("members") == "1"
	if q.Has("collapsed") && q.Get("collapsed") != "1" {
		return request, fmt.Errorf("collapsed must be 1")
	}
	request.Filters.Collapsed = q.Get("collapsed") == "1"
	if q.Has("attention") && q.Get("attention") != "1" {
		return request, fmt.Errorf("attention must be 1")
	}
	if request.Filters.Worktree == worktreeFilterMerged {
		request.Filters.Worktree = worktreeFilterSettled
	}
	if request.Filters.Worktree != "" && request.Filters.Worktree != worktreeFilterSettled {
		return request, fmt.Errorf("worktree must be settled")
	}
	if request.Filters.Status != "" {
		valid := false
		for _, kind := range []string{"unavailable", "waiting", "working", "limited", "stopped", "finishing", "queued", "offline", "idle"} {
			valid = valid || request.Filters.Status == kind
		}
		if !valid {
			return request, fmt.Errorf("invalid display status")
		}
	}
	if q.Has("limit") {
		limit, err := strconv.Atoi(q.Get("limit"))
		if err != nil || limit < 1 || limit > 200 {
			return request, fmt.Errorf("use a limit between 1 and 200")
		}
		request.Limit = limit
	}
	if q.Has("cursor") {
		cursor, ok := decodeSessionViewCursor(q.Get("cursor"))
		if !ok || cursor.Scope != request.Scope || cursor.Filters != request.Filters || request.Revision != "" {
			return request, errPresentationCursor
		}
		request.After = &cursor.After
	}
	if len(request.IDs) > 0 && (request.Revision == "" || request.After != nil) {
		return request, fmt.Errorf("member hydration requires a revision and no cursor")
	}
	return request, nil
}

func (d *Daemon) sessionViewHandler(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet {
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "method not allowed")
		return
	}
	request, err := parseSessionViewRequest(r, func(folder string) (string, error) {
		return projectresolve.ProjectHolding(r.Context(), d.Registry, folder)
	})
	if err != nil {
		status, code := http.StatusBadRequest, "invalid_view"
		if errors.Is(err, errPresentationCursor) {
			code = "invalid_cursor"
		}
		if errors.Is(err, projectresolve.ErrNoProject) {
			status, code = http.StatusNotFound, "not_found"
		}
		writeAPIError(w, status, code, err.Error())
		return
	}
	state, restored := d.restoredPage(request)
	if restored {
		writeDashboardJSON(w, http.StatusOK, state)
		return
	}
	state, err = d.readSessionView(r.Context(), request)
	if err != nil {
		status, code := http.StatusInternalServerError, "internal_error"
		if errors.Is(err, errPresentationChanged) {
			status, code = http.StatusConflict, "catalog_changed"
		}
		if errors.Is(err, errPresentationCursor) {
			status, code = http.StatusBadRequest, "invalid_cursor"
		}
		if errors.Is(err, errPresentationMember) {
			status, code = http.StatusBadRequest, "invalid_member"
		}
		writeAPIError(w, status, code, err.Error())
		return
	}
	w.Header().Set("Cache-Control", "no-store")
	tag := fmt.Sprintf(`"%s-%d-%t"`, state.View.Revision, request.Limit, request.Members)
	if request.After == nil && len(request.IDs) == 0 {
		w.Header().Set("ETag", tag)
		if r.Header.Get("If-None-Match") == tag {
			w.WriteHeader(http.StatusNotModified)
			return
		}
	}
	writeDashboardJSON(w, http.StatusOK, state)
}
