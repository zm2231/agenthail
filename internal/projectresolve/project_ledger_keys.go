package projectresolve

import (
	"encoding/json"
	"maps"
	"path"
	"slices"
	"strings"

	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
)

// ProjectLedgerKeys resolves any id a project is listed under (the snapshot's
// project id, a checkout's local id, bare or qualified by this host) to the
// key its ledger is kept under, the ledger its sessions write to.
type ProjectLedgerKeys struct {
	keys         *LedgerKeys
	links        ProjectLinkSet
	local        map[string]*CatalogProject
	remote       map[string]*CatalogProject
	coordinators []registry.CoordinatorSpec
	hostID       string
	listed       map[string]bool
}

func NewProjectLedgerKeys(reg *registry.Registry, hostID string) (*ProjectLedgerKeys, error) {
	keys, err := NewLedgerKeys(reg)
	if err != nil {
		return nil, err
	}
	links, err := LoadProjectLinks(reg)
	if err != nil {
		return nil, err
	}
	sightings, err := reg.CatalogProjectSightings()
	if err != nil {
		return nil, err
	}
	coordinators, err := reg.Coordinators()
	if err != nil {
		return nil, err
	}
	resolver := &ProjectLedgerKeys{keys: keys, links: links, local: map[string]*CatalogProject{}, remote: map[string]*CatalogProject{}, coordinators: coordinators, hostID: hostID}
	for _, sighting := range sightings {
		var found CatalogProject
		if json.Unmarshal(sighting.Project, &found) != nil || found.ID == "" {
			continue
		}
		seen := resolver.local
		if sighting.Remote {
			seen = resolver.remote
		}
		for _, id := range []string{found.ID, found.LocalID} {
			if earlier, listed := seen[id]; id != "" && (!listed || sighting.Remote && earlier.Key == "" && found.Key != "") {
				seen[id] = &found
			}
		}
	}
	return resolver, nil
}

// Of is the ledger key of the project listed under id; named is false when
// no project is listed under it. A project with no ledger, an implicit
// folder, is named with an empty key.
func (p *ProjectLedgerKeys) Of(id string) (key string, named bool, err error) {
	key, named, _, err = p.Listing(id)
	return key, named, err
}

// Listing is Of, with listed false when id is named only because it has a
// repository key's shape, not because a project here is listed under it.
func (p *ProjectLedgerKeys) Listing(id string) (key string, named, listed bool, err error) {
	id = strings.TrimSpace(id)
	if host, local, qualified := hosts.Split(id); qualified && host == p.hostID {
		id = local
	}
	if id == "" {
		return "", false, false, nil
	}
	if found := p.local[id]; found != nil {
		key, err := p.keys.Of(p.links.Apply(found))
		return key, true, true, err
	}
	for _, record := range p.keys.Records() {
		if record.Added && (record.ID == id || record.Key == id) {
			key, err := p.keys.Of(p.links.Apply(AddedCatalogProject(record, record.Key != "")))
			return key, true, true, err
		}
	}
	for _, spec := range p.coordinators {
		if lead := CoordinatorCatalogProject(spec); spec.HostID == "" && (lead.ID == id || lead.LocalID == id) {
			key, err := p.keys.Of(p.links.Apply(lead))
			return key, true, true, err
		}
	}
	if found := p.remote[id]; found != nil {
		key, err := p.elsewhere(found.ID, found.Key)
		return key, true, true, err
	}
	for _, spec := range p.coordinators {
		if spec.HostID != "" && spec.ProjectID == id {
			key, err := p.elsewhere(id, "")
			return key, true, true, err
		}
	}
	if hosts.ProjectKey(id) {
		key, err := p.keys.Of(&CatalogProject{ID: id, Key: id})
		return key, true, false, err
	}
	return "", false, false, nil
}

// Lists is false for a key Of only shapes from a repository id no project
// here is listed under.
func (p *ProjectLedgerKeys) Lists(key string) (bool, error) {
	if p.listed == nil {
		listed := map[string]bool{}
		var ids []string
		for id := range p.local {
			ids = append(ids, id)
		}
		for id := range p.remote {
			ids = append(ids, id)
		}
		for _, record := range p.keys.Records() {
			if record.Added {
				ids = append(ids, record.ID)
			}
		}
		for _, spec := range p.coordinators {
			ids = append(ids, spec.ProjectID)
		}
		for _, id := range ids {
			found, _, err := p.Of(id)
			if err != nil {
				return false, err
			}
			listed[found] = found != ""
		}
		p.listed = listed
	}
	return p.listed[key], nil
}

// A project known only from a paired host carries no local record, so its
// key follows from what it is: its repository's key, none for an implicit
// folder, and for an added folder without one, its own id's.
func (p *ProjectLedgerKeys) elsewhere(id, key string) (string, error) {
	switch {
	case key != "":
	case hosts.ProjectKey(id):
		key = id
	case strings.HasPrefix(id, CatalogImplicitProjectID("")):
		return "", nil
	default:
		key = registry.LedgerProjectKey(id)
	}
	return p.keys.Of(&CatalogProject{ID: id, Key: key})
}

// CoordinatorCatalogProject is the project of this host's coordinator spec
// when no session or added project names it. Added projects are always
// listed, so it is a repository's project, rooted at its main checkout.
func CoordinatorCatalogProject(spec registry.CoordinatorSpec) *CatalogProject {
	found := &CatalogProject{ID: spec.ProjectID, LocalID: CatalogImplicitProjectID(spec.ProjectRoot), DisplayName: CoordinatorProjectName(spec), RootPath: spec.ProjectRoot, Kind: CatalogProjectGit}
	if found.ID != found.LocalID {
		found.Key = found.ID
	}
	return found
}

// CoordinatorProjectName must match the name the project's sessions carry, or
// the project changes name once one is listed.
func CoordinatorProjectName(spec registry.CoordinatorSpec) string {
	repository, found := strings.CutPrefix(spec.ProjectID, hosts.RepositoryPrefix)
	if found && !strings.Contains(repository, hosts.Separator) {
		return path.Base(repository)
	}
	return CatalogProjectName(spec.ProjectRoot)
}

// Names maps each ledger key to the name of a project kept under it.
func (p *ProjectLedgerKeys) Names() (map[string]string, error) {
	names := map[string]string{}
	add := func(id, name string) error {
		if name == "" {
			return nil
		}
		key, _, err := p.Of(id)
		if err == nil && key != "" && names[key] == "" {
			names[key] = name
		}
		return err
	}
	listed := func(seen map[string]*CatalogProject) error {
		for _, id := range slices.Sorted(maps.Keys(seen)) {
			if err := add(id, seen[id].DisplayName); err != nil {
				return err
			}
		}
		return nil
	}
	if err := listed(p.local); err != nil {
		return nil, err
	}
	for _, record := range p.keys.Records() {
		if record.Added {
			if err := add(record.ID, record.Title); err != nil {
				return nil, err
			}
		}
	}
	if err := listed(p.remote); err != nil {
		return nil, err
	}
	return names, nil
}
