package daemon

import (
	"encoding/json"
	"fmt"
	"os"

	"github.com/zm2231/agenthail/internal/projectresolve"
	"github.com/zm2231/agenthail/internal/registry"
)

type unlistedHolds struct {
	works        map[string]registry.WorkRecord
	coordinators []registry.CoordinatorSpec
	settings     []registry.ProjectSetting
	links        []registry.ProjectLink
	linkSet      projectresolve.ProjectLinkSet
	ledgerKeys   *projectresolve.ProjectLedgerKeys
	board        func(key string) (hasWork bool, err error)
}

// unlistedProjects are the projects of this host's sessions the current list
// leaves out that still hold something to act on: a worktree not yet
// removed, a lead, active ledger work, or settings or links of their own. A
// folder gone from disk is left out unless a worktree of it remains.
func (holds unlistedHolds) unlistedProjects(candidates []registry.CatalogRetiredProject) ([]*projectresolve.CatalogProject, error) {
	projects := []*projectresolve.CatalogProject{}
	seen := map[string]bool{}
	for _, candidate := range candidates {
		var found projectresolve.CatalogProject
		if json.Unmarshal(candidate.Project, &found) != nil || found.ID == "" || seen[found.LocalID] {
			continue
		}
		keep := holds.worktree(candidate.Sessions)
		if !keep {
			held, err := holds.held(&found)
			if err != nil {
				return nil, err
			}
			keep = held && folderExists(found.RootPath)
		}
		if keep {
			seen[found.LocalID] = true
			projects = append(projects, &found)
		}
	}
	return projects, nil
}

func (holds unlistedHolds) worktree(sessions []string) bool {
	for _, id := range sessions {
		if work, found := holds.works[id]; found && work.Cleanup != registry.WorkCleanupRemoved {
			return true
		}
	}
	return false
}

func (holds unlistedHolds) held(found *projectresolve.CatalogProject) (bool, error) {
	names := func(id string) bool { return id != "" && (id == found.ID || id == found.LocalID) }
	survivor := holds.linkSet.IdOf(found.ID)
	for _, spec := range holds.coordinators {
		if spec.HostID == "" && (holds.linkSet.IdOf(spec.ProjectID) == survivor || spec.ProjectRoot != "" && spec.ProjectRoot == found.RootPath) {
			return true, nil
		}
	}
	for _, setting := range holds.settings {
		if names(setting.Project) {
			return true, nil
		}
	}
	for _, link := range holds.links {
		if names(link.Joined) || names(link.Survivor) {
			return true, nil
		}
	}
	key, _, err := holds.ledgerKeys.Of(found.ID)
	if err != nil {
		return false, fmt.Errorf("read the ledger of %s: %w", found.ID, err)
	}
	if key == "" {
		return false, nil
	}
	return holds.board(key)
}

func folderExists(path string) bool {
	if path == "" {
		return false
	}
	info, err := os.Stat(path)
	return err == nil && info.IsDir()
}

func (d *Daemon) boardHasActiveWork(key string) (bool, error) {
	board, err := d.ledgerStore().Board(key)
	if err != nil {
		return false, fmt.Errorf("read the ledger %s: %w", key, err)
	}
	return board.HasActiveWork(), nil
}
