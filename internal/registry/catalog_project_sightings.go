package registry

import (
	"encoding/json"
	"slices"
	"sync"
)

const catalogProjectSchema = `
INSERT OR IGNORE INTO catalog_project_version(id,version) VALUES(1,0);
DROP TRIGGER IF EXISTS catalog_project_version_added;
CREATE TRIGGER catalog_project_version_added AFTER INSERT ON catalog_sessions
BEGIN
	UPDATE catalog_project_version SET version=version+1;
END;
DROP TRIGGER IF EXISTS catalog_project_version_changed;
CREATE TRIGGER catalog_project_version_changed AFTER UPDATE OF session_id,host_project ON catalog_sessions
WHEN NEW.session_id IS NOT OLD.session_id OR NEW.host_project IS NOT OLD.host_project
BEGIN
	UPDATE catalog_project_version SET version=version+1;
END;
DROP TRIGGER IF EXISTS catalog_project_version_removed;
CREATE TRIGGER catalog_project_version_removed AFTER DELETE ON catalog_sessions
BEGIN
	UPDATE catalog_project_version SET version=version+1;
END;
DROP TRIGGER IF EXISTS catalog_project_version_host;
CREATE TRIGGER catalog_project_version_host AFTER UPDATE OF id,host_id ON sessions
WHEN (NEW.id IS NOT OLD.id OR NEW.host_id IS NOT OLD.host_id) AND EXISTS (SELECT 1 FROM catalog_sessions WHERE session_id IN (OLD.id,NEW.id))
BEGIN
	UPDATE catalog_project_version SET version=version+1;
END;`

type CatalogProjectSighting struct {
	Remote  bool
	Project json.RawMessage
}

type catalogProjectSightingsCache struct {
	sync.Mutex
	valid     bool
	version   int64
	sightings []CatalogProjectSighting
}

// CatalogProjectSightings is each distinct project the sessions here or on a
// paired host recorded, newest first. It is kept until a session's project
// changes; the order dates from that read, since a pass that only sees the
// sessions again moves observed_at without moving the version.
func (r *Registry) CatalogProjectSightings() ([]CatalogProjectSighting, error) {
	cache := &r.projectSightings
	cache.Lock()
	defer cache.Unlock()
	tx, err := r.read.Begin()
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()
	var version int64
	if err := tx.QueryRow(`SELECT version FROM catalog_project_version WHERE id=1`).Scan(&version); err != nil {
		return nil, err
	}
	if cache.valid && cache.version == version {
		return slices.Clone(cache.sightings), nil
	}
	rows, err := tx.Query(`SELECT s.host_id<>'' AS remote,cs.host_project,MAX(cs.observed_at) AS seen FROM catalog_sessions cs JOIN sessions s ON s.id=cs.session_id
		WHERE json_valid(cs.host_project) GROUP BY remote,cs.host_project ORDER BY seen DESC`)
	if err != nil {
		return nil, err
	}
	sightings, err := appendRows(nil, rows, func(row rowScanner) (CatalogProjectSighting, error) {
		var sighting CatalogProjectSighting
		var project []byte
		var seen string
		err := row.Scan(&sighting.Remote, &project, &seen)
		sighting.Project = project
		return sighting, err
	})
	if err != nil {
		return nil, err
	}
	cache.valid, cache.version, cache.sightings = true, version, sightings
	return slices.Clone(sightings), nil
}
