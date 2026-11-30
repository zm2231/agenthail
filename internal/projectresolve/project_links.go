package projectresolve

import (
	"fmt"
	"path"
	"path/filepath"
	"strings"

	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
)

// A link this host holds but cannot apply is held with its reason, and its
// joined project stays a project of its own.
type ProjectLinkSet struct {
	survivors map[string]string
	names     map[string]string
	Held      map[string]string
	moved     map[string]string
}

func LoadProjectLinks(reg *registry.Registry) (ProjectLinkSet, error) {
	set := ProjectLinkSet{survivors: map[string]string{}, names: map[string]string{}, Held: map[string]string{}, moved: map[string]string{}}
	if reg == nil {
		return set, nil
	}
	moved, err := reg.ProjectMoveTargets()
	if err != nil {
		return set, err
	}
	set.moved = moved
	links, err := reg.ProjectLinks()
	if err != nil {
		return set, err
	}
	records, err := reg.ListProjects()
	if err != nil {
		return set, err
	}
	active := map[string]string{}
	for _, link := range links {
		joined, survivor := set.movedID(link.Joined), set.movedID(link.Survivor)
		if link.Linked && joined != survivor {
			active[joined] = survivor
		}
	}
	for joined, survivor := range active {
		if _, chained := active[survivor]; chained {
			set.Held[joined] = fmt.Sprintf("%s is itself linked into another project", ProjectIDName(survivor, records))
			continue
		}
		held, err := reg.ProjectHistory(joined)
		if err != nil {
			return set, err
		}
		if len(held) > 0 {
			set.Held[joined] = fmt.Sprintf("%s already has %s of its own", ProjectIDName(joined, records), strings.Join(held, " and "))
			continue
		}
		set.survivors[joined] = survivor
		set.names[survivor] = ProjectIDName(survivor, records)
	}
	return set, nil
}

// A survivor may have no checkout on this host, so its name comes from its id.
func ProjectIDName(id string, records []registry.ProjectRecord) string {
	for _, record := range records {
		if (record.ID == id || record.Added && record.Key == id) && record.Title != "" {
			return record.Title
		}
	}
	if repository, found := strings.CutPrefix(id, hosts.RepositoryPrefix); found {
		repository, _, _ = strings.Cut(repository, "::")
		return path.Base(repository)
	}
	if folder, found := strings.CutPrefix(id, "implicit:"); found {
		return CatalogProjectName(filepath.Clean(folder))
	}
	return id
}

func (s ProjectLinkSet) movedID(id string) string {
	if to, moved := s.moved[id]; moved {
		return to
	}
	return id
}

func (s ProjectLinkSet) follow(found *CatalogProject) *CatalogProject {
	if found == nil {
		return nil
	}
	to, moved := s.moved[found.Key]
	if !moved {
		return found
	}
	followed := *found
	if followed.ID == found.Key {
		followed.ID = to
	}
	followed.Key = to
	return &followed
}

func (s ProjectLinkSet) survivorOf(found *CatalogProject) (string, bool) {
	if found == nil {
		return "", false
	}
	survivor, linked := s.survivors[found.ID]
	return survivor, linked
}

func (s ProjectLinkSet) IdOf(id string) string {
	if survivor, linked := s.survivors[id]; linked {
		return survivor
	}
	return id
}

// A paired host's row arrives already resolved. A link between shared
// projects reaches every host, so this host's own record of it decides, and
// a host that has not yet taken an unlink cannot keep the projects joined. A
// link naming the other host's own folder stays as that host resolved it.
func (s ProjectLinkSet) Apply(found *CatalogProject) *CatalogProject {
	if found != nil && found.LinkedFrom != nil && !registry.SharedProjectID(found.LinkedFrom.ID) {
		return found
	}
	return s.applyToOrigin(linkOrigin(found))
}

// applyOwn is Apply for a project this host resolved for one of its own
// rows, where a link of a local project is this host's to undo as well.
func (s ProjectLinkSet) applyOwn(found *CatalogProject) *CatalogProject {
	return s.applyToOrigin(linkOrigin(found))
}

func linkOrigin(found *CatalogProject) *CatalogProject {
	if found == nil || found.LinkedFrom == nil {
		return found
	}
	origin := *found
	origin.ID, origin.Key, origin.DisplayName, origin.LinkedFrom = found.LinkedFrom.ID, "", found.LinkedFrom.DisplayName, nil
	if registry.SharedProjectID(origin.ID) {
		origin.Key = origin.ID
	}
	return &origin
}

func (s ProjectLinkSet) applyToOrigin(found *CatalogProject) *CatalogProject {
	found = s.follow(found)
	survivor, linked := s.survivorOf(found)
	if !linked {
		return found
	}
	aliased := *found
	aliased.LinkedFrom = &CatalogProjectRef{ID: found.ID, DisplayName: found.DisplayName}
	aliased.ID, aliased.Key = survivor, ""
	if registry.SharedProjectID(survivor) {
		aliased.Key = survivor
	}
	aliased.DisplayName = s.names[survivor]
	return &aliased
}

func (s ProjectLinkSet) equal(other ProjectLinkSet) bool {
	return sameStrings(s.survivors, other.survivors) && sameStrings(s.names, other.names) && sameStrings(s.moved, other.moved)
}

func sameStrings(a, b map[string]string) bool {
	if len(a) != len(b) {
		return false
	}
	for key, value := range a {
		if other, found := b[key]; !found || other != value {
			return false
		}
	}
	return true
}
