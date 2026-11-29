package daemon

import (
	"slices"

	"github.com/zm2231/agenthail/internal/projectresolve"
)

func (d *Daemon) refreshProjectLinks() error {
	links, err := projectresolve.LoadProjectLinks(d.Registry)
	if err != nil {
		return err
	}
	d.catalogIdentities.SetLinks(links)
	return nil
}

// projectHistories holds, per project, where its repository's history places
// it and the repository it was read from on each host.
type projectHistories map[string]*projectHistory

type projectHistory struct {
	history      projectresolve.CatalogHistory
	repositories map[string]bool
}

func (histories projectHistories) add(found *projectresolve.CatalogProject, host dashboardHost) {
	if found.LinkedFrom != nil || found.History == nil || len(found.History.RootCommits) == 0 {
		return
	}
	entry := histories[found.ID]
	if entry == nil {
		entry = &projectHistory{history: *found.History, repositories: map[string]bool{}}
		histories[found.ID] = entry
	}
	entry.repositories[host.ID+"\x00"+found.History.MainRoot] = true
}

// suggest names each pair of projects at the same folder of repositories that
// share a root commit, once, on the project with fewer sessions, which is the
// one a link would usually join into the other. Two projects in one
// repository on a host, such as a worktree and its checkout, are one piece of
// work there and are not suggested.
func (histories projectHistories) suggest(byID map[string]*dashboardProject, order []string) {
	for i, left := range order {
		for _, right := range order[i+1:] {
			a, b := byID[left], byID[right]
			if a.LinkHeld != "" || b.LinkHeld != "" || !histories.same(left, right) {
				continue
			}
			if a.SessionCount > b.SessionCount {
				a, b = b, a
			}
			a.SameHistory = append(a.SameHistory, projectresolve.CatalogProjectRef{ID: b.ID, DisplayName: b.DisplayName})
		}
	}
}

func (histories projectHistories) same(left, right string) bool {
	a, b := histories[left], histories[right]
	if a == nil || b == nil || a.history.Path != b.history.Path || !shareRoot(a.history.RootCommits, b.history.RootCommits) {
		return false
	}
	for repository := range a.repositories {
		if b.repositories[repository] {
			return false
		}
	}
	return true
}

func shareRoot(a, b []string) bool {
	for _, root := range a {
		if slices.Contains(b, root) {
			return true
		}
	}
	return false
}
