package daemon

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"net/http"
	"net/url"
	"sort"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

type resolveMatch struct {
	ID        string              `json:"id"`
	Surface   surface.SurfaceKind `json:"surface"`
	Name      string              `json:"name,omitempty"`
	Alias     string              `json:"alias,omitempty"`
	Host      dashboardHost       `json:"host"`
	Exact     bool                `json:"exact"`
	Project   string              `json:"project,omitempty"`
	Archived  bool                `json:"archived,omitempty"`
	StartedBy []string            `json:"startedBy,omitempty"`
	Mirrored  bool                `json:"-"`
}

type resolveResponse struct {
	Matches []resolveMatch `json:"matches"`
	Errors  []string       `json:"errors,omitempty"`
	// Ambiguous holds the hosts that named several sessions for the target;
	// Errors holds 409s without candidates, which a host that predates
	// candidates sends for any failure.
	Ambiguous []string `json:"ambiguous,omitempty"`
}

var apiResolveTimeout = 10 * time.Second

func (d *Daemon) apiResolveHandler(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet {
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use GET for this endpoint.")
		return
	}
	target := strings.TrimSpace(r.URL.Query().Get("target"))
	if target == "" {
		writeAPIError(w, http.StatusBadRequest, "invalid_request", "A target is required.")
		return
	}
	ctx, cancel := context.WithTimeout(r.Context(), apiResolveTimeout)
	defer cancel()
	if r.URL.Query().Get("scope") == "remote" {
		if _, fromHost := requestingHost(r.Context()); fromHost {
			writeAPIError(w, http.StatusConflict, "host_transit", "a paired host's request is not passed on to other hosts")
			return
		}
		candidates := d.pairedHosts()
		if hostRef := strings.TrimSpace(r.URL.Query().Get("host")); hostRef != "" {
			host, ok := d.pairedHost(hostRef)
			if !ok {
				writeAPIError(w, http.StatusNotFound, "host_not_found", fmt.Sprintf("No paired host is named %q.", hostRef))
				return
			}
			candidates = []*pairedHost{host}
		}
		writeDashboardJSON(w, http.StatusOK, d.resolveRemote(ctx, candidates, target))
		return
	}
	matches, err := d.resolveLocal(ctx, target)
	if ambiguous := (registry.AmbiguousTargetError{}); errors.As(err, &ambiguous) {
		writeAPIErrorWith(w, http.StatusConflict, "ambiguous_target", err.Error(), map[string]any{"candidates": ambiguous.Candidates})
		return
	}
	if err != nil {
		writeAPIError(w, http.StatusInternalServerError, "resolve_failed", err.Error())
		return
	}
	writeDashboardJSON(w, http.StatusOK, resolveResponse{Matches: matches})
}

func (d *Daemon) resolveLocal(ctx context.Context, target string) ([]resolveMatch, error) {
	host := d.localHost()
	lookup := target
	if !strings.HasPrefix(target, "@") || !strings.Contains(target, "/") {
		lookup = strings.TrimPrefix(target, "@")
	}
	named := strings.HasPrefix(target, "@") && !strings.Contains(target, "/")
	resolve := d.Registry.ResolveTarget
	if named {
		resolve = func(name string) (string, error) { return d.Registry.ExactTarget("", name) }
	}
	sid, err := resolve(lookup)
	if err == nil {
		session, lookupErr := d.Registry.Session(sid)
		if lookupErr != nil {
			return nil, lookupErr
		}
		alias, _ := d.Registry.ReverseAlias(sid)
		project := d.resolveProject(*session)
		archived, err := d.Registry.SessionArchived(sid)
		if err != nil {
			return nil, err
		}
		chain, err := d.starterChain(sid)
		if err != nil {
			return nil, err
		}
		return []resolveMatch{{ID: sid, Surface: session.Surface, Name: session.Name, Alias: alias, Host: host, Exact: named || d.Registry.NamesSession(*session, target), Project: project, Archived: archived, StartedBy: chain}}, nil
	}
	if !errors.Is(err, sql.ErrNoRows) {
		return nil, err
	}
	matches := []resolveMatch{}
	if named {
		return matches, nil
	}
	for _, adapter := range d.Surfaces {
		if !surface.SearchedUnqualified(adapter) {
			continue
		}
		session, resolveErr := adapter.Resolve(ctx, lookup)
		if resolveErr != nil {
			if ctxErr := ctx.Err(); ctxErr != nil {
				return nil, fmt.Errorf("resolve %q did not finish: %w", target, ctxErr)
			}
			continue
		}
		alias, _ := d.Registry.ReverseAlias(session.ID)
		project := d.resolveProject(*session)
		archived, err := d.Registry.SessionArchived(session.ID)
		if err != nil {
			return nil, err
		}
		chain, err := d.starterChain(session.ID)
		if err != nil {
			return nil, err
		}
		matches = append(matches, resolveMatch{ID: session.ID, Surface: session.Surface, Name: session.Name, Alias: alias, Host: host, Exact: d.Registry.NamesSession(*session, lookup), Project: project, Archived: archived, StartedBy: chain})
	}
	return matches, nil
}

func (d *Daemon) resolveProject(session surface.Session) string {
	project, err := d.sessionProject(session)
	if err != nil || project == nil {
		return ""
	}
	return project.ID
}

func (d *Daemon) resolveRemote(ctx context.Context, candidates []*pairedHost, target string) resolveResponse {
	result := resolveResponse{Matches: []resolveMatch{}}
	for _, host := range candidates {
		state, _ := host.status()
		if state == hostStateConnected {
			var answer resolveResponse
			err := host.client.GetJSON(ctx, "/api/v1/resolve", url.Values{"target": []string{target}}, &answer)
			if err == nil {
				for _, match := range answer.Matches {
					match.ID = hosts.Qualify(host.record.ID, match.ID)
					match.Host = host.ref()
					for index, starter := range match.StartedBy {
						match.StartedBy[index] = d.fromPairedHost(host.record.ID, starter)
					}
					result.Matches = append(result.Matches, match)
				}
				continue
			}
			var status hosts.StatusError
			if errors.As(err, &status) && (status.Status == http.StatusConflict || status.Code == "resolve_failed") {
				line := fmt.Sprintf("%s: %s", host.record.Name, status.Message)
				if status.Code == "ambiguous_target" && len(status.Candidates) > 0 {
					result.Ambiguous = append(result.Ambiguous, line)
				} else {
					result.Errors = append(result.Errors, line)
				}
				continue
			}
			if ctxErr := ctx.Err(); ctxErr != nil {
				result.Errors = append(result.Errors, fmt.Sprintf("%s: resolving %q did not finish: %v", host.record.Name, target, ctxErr))
				continue
			}
		}
		result.Matches = append(result.Matches, d.resolveMirrored(host, target)...)
	}
	sort.Slice(result.Matches, func(i, j int) bool { return result.Matches[i].ID < result.Matches[j].ID })
	return result
}

func (d *Daemon) resolveMirrored(host *pairedHost, target string) []resolveMatch {
	found, err := d.Registry.MatchHostSessions(host.record.ID, target)
	if err != nil || len(found) == 0 {
		return nil
	}
	refs, err := d.Registry.LiveHostSessions()
	if err != nil {
		return nil
	}
	rows := mirroredRows(refs)
	matches := []resolveMatch{}
	for _, match := range found {
		id := hosts.Qualify(host.record.ID, match.ID)
		matches = append(matches, resolveMatch{ID: id, Surface: match.Surface, Name: match.Name, Alias: match.Alias, Host: host.ref(), Exact: true, StartedBy: mirroredStarterChain(id, rows), Mirrored: true})
	}
	return matches
}
