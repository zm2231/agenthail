package registry

import "encoding/json"

const liveLocalSession = `s.host_id='' AND NOT EXISTS (SELECT 1 FROM session_archive a WHERE a.session_id=s.id)`

// SessionRef orders sessions by registration, which never changes for a session and puts new ones last.
type SessionRef struct {
	ID    string
	Order int64
}

func (r *Registry) LiveLocalSessions() ([]SessionRef, error) {
	return queryRows(r.read, nil, func(row rowScanner) (SessionRef, error) {
		var ref SessionRef
		err := row.Scan(&ref.ID, &ref.Order)
		return ref, err
	}, `SELECT s.id,s.rowid FROM sessions s WHERE `+liveLocalSession+` ORDER BY s.rowid`)
}

// LiveLocalSessionsInProject lists the live local sessions catalog discovery
// last recorded in projectID.
func (r *Registry) LiveLocalSessionsInProject(projectID string) ([]SessionRef, error) {
	return queryRows(r.read, nil, func(row rowScanner) (SessionRef, error) {
		var ref SessionRef
		err := row.Scan(&ref.ID, &ref.Order)
		return ref, err
	}, `SELECT s.id,s.rowid FROM sessions s JOIN catalog_sessions cs ON cs.session_id=s.id
		WHERE `+liveLocalSession+` AND json_valid(cs.host_project) AND json_extract(cs.host_project,'$.id')=? ORDER BY s.rowid`, projectID)
}

// LiveLocalSessionsAmong lists which of ids are live local sessions.
func (r *Registry) LiveLocalSessionsAmong(ids []string) ([]SessionRef, error) {
	if len(ids) == 0 {
		return nil, nil
	}
	encoded, err := json.Marshal(ids)
	if err != nil {
		return nil, err
	}
	return queryRows(r.read, nil, func(row rowScanner) (SessionRef, error) {
		var ref SessionRef
		err := row.Scan(&ref.ID, &ref.Order)
		return ref, err
	}, `SELECT s.id,s.rowid FROM sessions s WHERE s.id IN (SELECT value FROM json_each(?)) AND `+liveLocalSession+` ORDER BY s.rowid`, string(encoded))
}

// HostSessionRef is a paired host's session as this host mirrors it, with the
// alias, project and starter that host gives it. AgentAsk is the open ask its
// row shows routed to an agent rather than the person; only that host knows
// which agent.
type HostSessionRef struct {
	SessionRef
	HostID    string
	Alias     string
	Project   json.RawMessage
	StartedBy string
	AgentAsk  string
}

func (r *Registry) LiveHostSessions() ([]HostSessionRef, error) {
	return queryRows(r.read, nil, func(row rowScanner) (HostSessionRef, error) {
		var ref HostSessionRef
		var project []byte
		err := row.Scan(&ref.ID, &ref.Order, &ref.HostID, &ref.Alias, &project, &ref.StartedBy, &ref.AgentAsk)
		ref.Project = project
		return ref, err
	}, `SELECT s.id,s.rowid,s.host_id,coalesce(json_extract(cs.projection_fingerprint,'$.alias'),''),cs.host_project,coalesce(json_extract(cs.projection_fingerprint,'$.startedBy'),''),
		coalesce(CASE WHEN json_extract(cs.projection_fingerprint,'$.ask.routedTo')<>'`+AskToPerson+`' AND json_extract(cs.projection_fingerprint,'$.ask.answeredAt') IS NULL THEN json_extract(cs.projection_fingerprint,'$.ask.id') END,'') FROM sessions s JOIN catalog_sessions cs ON cs.session_id=s.id
		WHERE s.host_id<>'' AND cs.retired=0 AND cs.unavailable_reason='' AND NOT EXISTS (SELECT 1 FROM session_archive a WHERE a.session_id=s.id) ORDER BY s.rowid`)
}

// An archived session stays a descendant, so its starter can still restore it.
func (r *Registry) SessionDescendants(sessionID string) ([]string, error) {
	return queryRows(r.read, nil, scanString, `WITH RECURSIVE spawned(id) AS (
		SELECT session_id FROM session_origins WHERE creator_session_id=?
		UNION SELECT o.session_id FROM session_origins o JOIN spawned ON o.creator_session_id=spawned.id)
		SELECT s.id FROM spawned JOIN sessions s ON s.id=spawned.id WHERE s.host_id=''`, sessionID)
}

func (r *Registry) SessionChildren(sessionID string) ([]string, error) {
	return queryRows(r.read, nil, scanString, `SELECT s.id FROM session_origins o JOIN sessions s ON s.id=o.session_id WHERE o.creator_session_id=? AND `+liveLocalSession+` ORDER BY s.rowid`, sessionID)
}

func (r *Registry) RunningChildren(creatorID string) ([]string, error) {
	return queryRows(r.read, nil, scanString, `SELECT s.id FROM session_origins o JOIN sessions s ON s.id=o.session_id WHERE o.creator_session_id=? AND (s.status='busy' OR (s.status<>'offline' AND EXISTS (SELECT 1 FROM tasks t WHERE t.child_session_id=s.id AND t.state='running'))) AND NOT EXISTS (SELECT 1 FROM tasks t WHERE t.child_session_id=s.id AND t.stalled=1) AND `+liveLocalSession+`
		UNION SELECT t.child_session_id FROM tasks t JOIN sessions s ON s.id=t.child_session_id WHERE t.parent_session_id=? AND s.host_id<>'' AND t.state='running' AND t.stalled=0
		ORDER BY 1`, creatorID, creatorID)
}

const maxSpawnerChain = 64

// SessionAncestors is the spawner chain, nearest first; the depth bound ends a creator cycle.
func (r *Registry) SessionAncestors(sessionID string) ([]string, error) {
	return queryRows(r.read, nil, scanString, `WITH RECURSIVE spawners(id, depth) AS (
		SELECT creator_session_id, 1 FROM session_origins WHERE session_id=? AND creator_session_id<>''
		UNION ALL SELECT o.creator_session_id, spawners.depth+1 FROM session_origins o JOIN spawners ON o.session_id=spawners.id WHERE o.creator_session_id<>'' AND spawners.depth<?)
		SELECT id FROM spawners ORDER BY depth`, sessionID, maxSpawnerChain)
}

// SessionArchivedWhereItRuns reports a session archived here or, for one a paired host owns, archived on that host:
// a paired host's archive is not recorded here, only in the row it sends.
func (r *Registry) SessionArchivedWhereItRuns(sessionID string) (bool, error) {
	var archived bool
	err := r.read.QueryRow(`SELECT EXISTS(SELECT 1 FROM session_archive WHERE session_id=?1)
		OR EXISTS(SELECT 1 FROM sessions s JOIN catalog_sessions cs ON cs.session_id=s.id
			WHERE s.id=?1 AND s.host_id<>'' AND COALESCE(json_extract(cs.projection_fingerprint,'$.archived'),0)=1)`, sessionID).Scan(&archived)
	return archived, err
}

func (r *Registry) SessionArchived(sessionID string) (bool, error) {
	var archived bool
	err := r.read.QueryRow(`SELECT EXISTS(SELECT 1 FROM session_archive WHERE session_id=?)`, sessionID).Scan(&archived)
	return archived, err
}
