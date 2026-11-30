package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"slices"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/github"
	"github.com/zm2231/agenthail/internal/hosts"
)

const (
	githubReadPath    = "/api/v1/host/github"
	githubReadTimeout = 90 * time.Second

	githubReadUnavailable = "github_unavailable"
	githubReadRateLimited = "github_rate_limited"
	githubReadNotFound    = "not_found"
)

type githubReadRequest struct {
	Op       string          `json:"op"`
	Ref      *github.Ref     `json:"ref,omitempty"`
	Branches []github.Branch `json:"branches,omitempty"`
	Host     string          `json:"host,omitempty"`
	Refs     []github.Ref    `json:"refs,omitempty"`
	Releases []github.Repo   `json:"releases,omitempty"`
}

type githubBranchPulls struct {
	Branch github.Branch        `json:"branch"`
	Pulls  []github.PullRequest `json:"pulls"`
}

type githubWatchWire struct {
	Viewer        string          `json:"viewer"`
	Statuses      []github.Status `json:"statuses"`
	Releases      []githubRelease `json:"releases,omitempty"`
	RateRemaining int             `json:"rateRemaining"`
	RateResetAt   time.Time       `json:"rateResetAt"`
}

type githubRelease struct {
	Repo    github.Repo    `json:"repo"`
	Release github.Release `json:"release"`
}

type githubReadReply struct {
	Pull     *github.PullRequest `json:"pull,omitempty"`
	Branches []githubBranchPulls `json:"branches,omitempty"`
	Watch    *githubWatchWire    `json:"watch,omitempty"`
}

type routedGitHub struct{ d *Daemon }

func (g routedGitHub) PullRequest(ctx context.Context, ref github.Ref) (github.PullRequest, error) {
	pr, err := g.d.localGitHub.PullRequest(ctx, ref)
	if !githubUnavailable(err) {
		return pr, err
	}
	reply, err := g.d.readGitHubOnPeer(ctx, githubReadRequest{Op: "pull", Ref: &ref}, err)
	if err != nil {
		return github.PullRequest{}, err
	}
	if reply.Pull == nil {
		return github.PullRequest{}, errors.New("a paired host answered a pull request read without one")
	}
	return *reply.Pull, nil
}

func (g routedGitHub) BranchPullRequests(ctx context.Context, branches []github.Branch) (map[github.Branch][]github.PullRequest, error) {
	found, err := g.d.localGitHub.BranchPullRequests(ctx, branches)
	if !githubUnavailable(err) {
		return found, err
	}
	reply, err := g.d.readGitHubOnPeer(ctx, githubReadRequest{Op: "branches", Branches: branches}, err)
	if err != nil {
		return nil, err
	}
	found = map[github.Branch][]github.PullRequest{}
	for _, entry := range reply.Branches {
		found[entry.Branch] = entry.Pulls
	}
	return found, nil
}

func (g routedGitHub) Watch(ctx context.Context, host string, refs []github.Ref, releases []github.Repo) (github.Watch, error) {
	watch, err := g.d.localGitHub.Watch(ctx, host, refs, releases)
	if !githubUnavailable(err) {
		return watch, err
	}
	reply, err := g.d.readGitHubOnPeer(ctx, githubReadRequest{Op: "watch", Host: host, Refs: refs, Releases: releases}, err)
	if err != nil {
		return github.Watch{}, err
	}
	if reply.Watch == nil {
		return github.Watch{}, errors.New("a paired host answered a pull request watch without one")
	}
	watch = github.Watch{Viewer: reply.Watch.Viewer, Statuses: map[github.Ref]github.Status{}, Releases: map[github.Repo]github.Release{}, RateRemaining: reply.Watch.RateRemaining, RateResetAt: reply.Watch.RateResetAt}
	for _, status := range reply.Watch.Statuses {
		watch.Statuses[status.Ref] = status
	}
	for _, release := range reply.Watch.Releases {
		watch.Releases[release.Repo] = release.Release
	}
	return watch, nil
}

func githubUnavailable(err error) bool {
	var unavailable *github.UnavailableError
	return errors.As(err, &unavailable)
}

func (d *Daemon) readGitHubOnPeer(ctx context.Context, request githubReadRequest, local error) (githubReadReply, error) {
	tried := []string{"this host: " + local.Error()}
	for _, host := range d.githubReadHosts() {
		if state, _ := host.status(); state != hostStateConnected {
			tried = append(tried, host.record.Name+": not connected")
			continue
		}
		reply, err := d.readGitHubOn(ctx, host, request)
		if err == nil {
			return reply, nil
		}
		var status hosts.StatusError
		if errors.As(err, &status) {
			switch {
			case status.Code == githubReadNotFound:
				return githubReadReply{}, github.ErrNotFound
			case status.Code == githubReadRateLimited:
				return githubReadReply{}, &github.RateLimitedError{Message: status.Message + " (on " + host.record.Name + ")"}
			case status.Code == githubReadUnavailable:
				tried = append(tried, host.record.Name+": "+status.Message)
			case status.Status == http.StatusNotFound:
				tried = append(tried, host.record.Name+": its Agenthail is too old to read GitHub for other hosts")
			default:
				return githubReadReply{}, fmt.Errorf("%s: %s", host.record.Name, status.Message)
			}
			continue
		}
		if ctx.Err() != nil {
			return githubReadReply{}, ctx.Err()
		}
		tried = append(tried, fmt.Sprintf("%s: did not answer (%v)", host.record.Name, err))
	}
	return githubReadReply{}, &github.UnavailableError{Reason: "no host here can reach GitHub (" + strings.Join(tried, "; ") + ")"}
}

func (d *Daemon) readGitHubOn(ctx context.Context, host *pairedHost, request githubReadRequest) (githubReadReply, error) {
	ctx, cancel := context.WithTimeout(ctx, githubReadTimeout)
	defer cancel()
	var reply githubReadReply
	err := d.ledgerHostCall(ctx, host, http.MethodPost, githubReadPath, nil, request, &reply)
	return reply, err
}

func (d *Daemon) githubReadHosts() []*pairedHost {
	var owners []string
	if store := d.ledgerStore(); store != nil {
		if keys, err := store.RemotelyOwned(); err == nil {
			for _, key := range keys {
				if owner, err := store.RemoteOwner(key); err == nil && owner != "" && !slices.Contains(owners, owner) {
					owners = append(owners, owner)
				}
			}
		}
	}
	paired := d.pairedHosts()
	slices.SortStableFunc(paired, func(a, b *pairedHost) int {
		return ownerRank(owners, a.record.ID) - ownerRank(owners, b.record.ID)
	})
	return paired
}

func ownerRank(owners []string, hostID string) int {
	if i := slices.Index(owners, hostID); i >= 0 {
		return i
	}
	return len(owners)
}

func (d *Daemon) registerGitHubReadRoutes(mux *http.ServeMux, dashboard *dashboardServer) {
	mux.HandleFunc(githubReadPath, d.apiV1Guard(dashboard, "read", d.hostOnly(d.apiGitHubReadHandler)))
}

func (d *Daemon) apiGitHubReadHandler(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "Use POST for this endpoint.")
		return
	}
	// Answer from this host's gh only: a forwarded read must never forward
	// again, or two hosts without a sign-in would bounce it between them.
	var request githubReadRequest
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, apiRequestBodyLimit)).Decode(&request); err != nil {
		writeAPIError(w, http.StatusBadRequest, "invalid_json", err.Error())
		return
	}
	ctx, cancel := context.WithTimeout(r.Context(), githubReadTimeout)
	defer cancel()
	var reply githubReadReply
	var err error
	switch request.Op {
	case "pull":
		if request.Ref == nil {
			writeAPIError(w, http.StatusBadRequest, "invalid_request", "pull takes ref.")
			return
		}
		var pr github.PullRequest
		if pr, err = d.localGitHub.PullRequest(ctx, *request.Ref); err == nil {
			reply.Pull = &pr
		}
	case "branches":
		var found map[github.Branch][]github.PullRequest
		if found, err = d.localGitHub.BranchPullRequests(ctx, request.Branches); err == nil {
			for _, branch := range request.Branches {
				if pulls, ok := found[branch]; ok {
					reply.Branches = append(reply.Branches, githubBranchPulls{Branch: branch, Pulls: pulls})
				}
			}
		}
	case "watch":
		var watch github.Watch
		if watch, err = d.localGitHub.Watch(ctx, request.Host, request.Refs, request.Releases); err == nil {
			wire := githubWatchWire{Viewer: watch.Viewer, RateRemaining: watch.RateRemaining, RateResetAt: watch.RateResetAt}
			for _, ref := range request.Refs {
				if status, ok := watch.Statuses[ref]; ok && !slices.ContainsFunc(wire.Statuses, func(s github.Status) bool { return s.Ref == ref }) {
					wire.Statuses = append(wire.Statuses, status)
				}
			}
			for _, repo := range request.Releases {
				if release, ok := watch.Releases[repo]; ok && !slices.ContainsFunc(wire.Releases, func(r githubRelease) bool { return r.Repo == repo }) {
					wire.Releases = append(wire.Releases, githubRelease{Repo: repo, Release: release})
				}
			}
			reply.Watch = &wire
		}
	default:
		writeAPIError(w, http.StatusBadRequest, "invalid_request", "op must be pull, branches or watch.")
		return
	}
	var unavailable *github.UnavailableError
	var limited *github.RateLimitedError
	switch {
	case err == nil:
		writeDashboardJSON(w, http.StatusOK, reply)
	case errors.As(err, &unavailable):
		writeAPIError(w, http.StatusConflict, githubReadUnavailable, unavailable.Reason)
	case errors.As(err, &limited):
		writeAPIError(w, http.StatusTooManyRequests, githubReadRateLimited, limited.Message)
	case errors.Is(err, github.ErrNotFound):
		writeAPIError(w, http.StatusNotFound, githubReadNotFound, err.Error())
	default:
		writeAPIError(w, http.StatusBadGateway, "github_failed", err.Error())
	}
}
