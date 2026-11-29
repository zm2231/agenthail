package daemon

import (
	"context"
	"errors"
	"fmt"
	"net/http"
	"os/exec"
	"slices"
	"strconv"
	"strings"

	"github.com/zm2231/agenthail/internal/broadcast"
	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/github"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func prSource(p principal) string {
	if p.Kind == principalSession || p.Claimed == daemonapi.CLIActor && p.DashboardBearer {
		return registry.PRSourceAgent
	}
	return registry.PRSourcePerson
}

func (d *Daemon) doPR(ctx context.Context, p principal, session *surface.Session, request dashboardActionRequest) (actionResult, error) {
	switch request.Op {
	case "link", "unlink", "watch", "unwatch":
	default:
		return actionResult{}, invalidRequest("op must be link, unlink, watch or unwatch")
	}
	if (request.Item != "" || request.Project != "") && request.Op != "link" {
		return actionResult{}, invalidRequest("item and project name the work a pull request is for; only link takes them")
	}
	if request.Project != "" && request.Item == "" {
		return actionResult{}, invalidRequest("project names the ledger of the work item; name the item too")
	}
	itemLedger := ""
	if request.Item != "" {
		var err error
		if itemLedger, err = d.heldItemLedger(*session, request.Item, request.Project); err != nil {
			return actionResult{}, err
		}
	}
	ref, err := d.resolvePRRef(ctx, session, request.PR, request.Repo)
	if err != nil {
		return actionResult{}, err
	}
	repo := ref.Repo.String()
	watchedBefore := false
	if before, linked, err := d.Registry.SessionPR(session.ID, repo, ref.Number); err == nil && linked {
		watchedBefore = before.Watch
	}
	switch request.Op {
	case "link":
		pr, err := d.github.PullRequest(ctx, ref)
		if err != nil {
			return actionResult{}, githubFailure(ref, err)
		}
		if err := d.prs.Link(registry.SessionPR{SessionID: session.ID, Repo: repo, Number: ref.Number, URL: pr.URL, Source: prSource(p), Title: pr.Title, State: pr.State, HeadSHA: pr.HeadSHA, ItemLedger: itemLedger, ItemID: request.Item}, true); err != nil {
			return actionResult{}, actionFailed(http.StatusInternalServerError, "internal_error", err.Error())
		}
	case "unlink":
		changed, err := d.prs.Unlink(session.ID, repo, ref.Number)
		if err != nil {
			return actionResult{}, actionFailed(http.StatusInternalServerError, "internal_error", err.Error())
		}
		if !changed {
			return actionResult{}, actionFailed(http.StatusNotFound, "not_found", fmt.Sprintf("%s is not linked to this session", ref.URL()))
		}
	default:
		watch, found := request.Op == "watch", false
		_, err := d.changePRs(func(r *registry.Registry) (bool, error) {
			before, linked, err := r.SessionPR(session.ID, repo, ref.Number)
			if err != nil || !linked {
				return false, err
			}
			found, err = r.SetPRWatch(session.ID, repo, ref.Number, watch)
			return found && before.Watch != watch, err
		})
		if err != nil {
			return actionResult{}, actionFailed(http.StatusInternalServerError, "internal_error", err.Error())
		}
		if !found {
			return actionResult{}, actionFailed(http.StatusNotFound, "not_found", fmt.Sprintf("%s is not linked to this session; link it first", ref.URL()))
		}
	}
	if !watchedBefore && (request.Op == "link" || request.Op == "watch") {
		if err := d.prs.ReadNow(ctx, session.ID, repo, ref.Number); err != nil {
			d.log.Printf("read %s for %s: %s", ref.URL(), d.resolveDisplay(session.ID), err)
		}
	}
	prs, err := d.Registry.PRsForSession(session.ID)
	if err != nil {
		return actionResult{}, actionFailed(http.StatusInternalServerError, "internal_error", err.Error())
	}
	return actionOK(map[string]any{"ok": true, "sessionId": session.ID, "prs": d.prs.Views(prs)}), nil
}

// heldItemLedger is the key of the ledger on which the session holds the work
// item itemID: the one project names, by project name, id or ledger key, else
// the only ledger it holds that id on.
func (d *Daemon) heldItemLedger(session surface.Session, itemID, project string) (string, error) {
	held, err := d.heldWork(session)
	if err != nil {
		return "", err
	}
	named := strings.TrimSpace(project)
	if named != "" && !slices.ContainsFunc(held, func(h heldWork) bool { return h.key == named }) {
		found, err := broadcast.FindProject(d.Registry, named)
		if err != nil {
			return "", invalidRequest(err.Error())
		}
		if named, err = d.projectLedgerKey(found); err != nil {
			return "", err
		}
		if named == "" {
			return "", invalidRequest(found.DisplayName + " has no ledger")
		}
	}
	var keys []string
	for _, h := range held {
		if h.item.ID == itemID && (named == "" || h.key == named) {
			keys = append(keys, h.key)
		}
	}
	switch len(keys) {
	case 0:
		if named != "" {
			return "", invalidRequest(fmt.Sprintf("%s does not hold work item %s on %s", d.resolveDisplay(session.ID), itemID, named))
		}
		return "", invalidRequest(fmt.Sprintf("%s does not hold work item %s", d.resolveDisplay(session.ID), itemID))
	case 1:
		return keys[0], nil
	}
	return "", invalidRequest(fmt.Sprintf("%s holds a work item %s on each of %s; name the one it is for with project", d.resolveDisplay(session.ID), itemID, strings.Join(keys, " and ")))
}

func githubFailure(ref github.Ref, err error) error {
	var unavailable *github.UnavailableError
	switch {
	case errors.As(err, &unavailable):
		return actionFailed(http.StatusConflict, "github_refused", "cannot read pull requests: "+unavailable.Reason)
	case errors.Is(err, github.ErrNotFound):
		return actionFailed(http.StatusNotFound, "not_found", fmt.Sprintf("%s was not found, or gh's sign-in cannot see it", ref.URL()))
	}
	return actionFailed(http.StatusBadGateway, "github_failed", err.Error())
}

func (d *Daemon) resolvePRRef(ctx context.Context, session *surface.Session, raw, repoArg string) (github.Ref, error) {
	raw = strings.TrimPrefix(strings.TrimSpace(raw), "#")
	if raw == "" {
		return github.Ref{}, invalidRequest("pr is required: a pull request URL, or its number")
	}
	if ref, ok := github.ParseURL(raw); ok {
		return ref, nil
	}
	number, err := strconv.Atoi(raw)
	if err != nil || number < 1 {
		return github.Ref{}, invalidRequest("pr must be a pull request URL or a number")
	}
	if repoArg != "" {
		repo, ok := github.ParseRepo(repoArg)
		if !ok {
			return github.Ref{}, invalidRequest("repo must be owner/name or host/owner/name")
		}
		return github.Ref{Repo: repo, Number: number}, nil
	}
	linked, err := d.Registry.PRsForSession(session.ID)
	if err != nil {
		return github.Ref{}, actionFailed(http.StatusInternalServerError, "internal_error", err.Error())
	}
	var matches []github.Ref
	for _, pr := range linked {
		if repo, ok := github.ParseRepo(pr.Repo); ok && pr.Number == number {
			matches = append(matches, github.Ref{Repo: repo, Number: number})
		}
	}
	switch len(matches) {
	case 1:
		return matches[0], nil
	case 0:
	default:
		return github.Ref{}, invalidRequest(fmt.Sprintf("this session has pull request %d in more than one repository; pass repo", number))
	}
	repo, err := d.sessionRepo(ctx, session)
	if err != nil {
		return github.Ref{}, err
	}
	return github.Ref{Repo: repo, Number: number}, nil
}

func (d *Daemon) sessionRepo(ctx context.Context, session *surface.Session) (github.Repo, error) {
	dir := session.Cwd
	if record, found, err := d.Registry.WorkForSession(session.ID); err == nil && found {
		dir = record.WorktreePath
	}
	if dir == "" {
		return github.Repo{}, invalidRequest("this session has no folder to find its repository from; pass repo")
	}
	out, err := exec.CommandContext(ctx, "git", "-C", dir, "remote", "get-url", "origin").Output()
	if err != nil {
		return github.Repo{}, invalidRequest("the session's folder has no origin remote; pass repo")
	}
	repo, ok := github.ParseRepo(string(out))
	if !ok {
		return github.Repo{}, invalidRequest(fmt.Sprintf("origin %s is not a GitHub repository; pass repo", strings.TrimSpace(string(out))))
	}
	return repo, nil
}
