package registry

import (
	"database/sql"
	"encoding/json"
	"fmt"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
)

type CatalogSessionState struct {
	Session               surface.Session
	HostID                string
	Project               json.RawMessage
	Checkout              json.RawMessage
	UnavailableReason     string
	ObservedAt            time.Time
	ProjectionFingerprint string
	Freshness             CatalogFreshness
	RegisteredAt          time.Time
	// HostQueueCount is the queue count the owning host reported for a
	// mirrored row; the projection adds this daemon's held sends to it.
	HostQueueCount int
	// Update, when set, writes only the fields its writer owns. Without it
	// the write registers the whole row, as a discovery pass does from what
	// it listed.
	Update *SessionUpdate
}

type CatalogFreshness struct {
	Generation uint64    `json:"generation"`
	ObservedAt time.Time `json:"observedAt"`
	Stale      bool      `json:"stale"`
}

type CatalogSnapshot struct {
	HostEpoch  string
	CatalogSeq uint64
	Sessions   []CatalogSessionState
	Surfaces   []CatalogSurfaceState
	Listing    CatalogListing
	// RetiredProjects are this host's checkouts that the rows the snapshot
	// leaves out as retired name.
	RetiredProjects []CatalogRetiredProject
}

type CatalogSurfaceState struct {
	Surface    surface.SurfaceKind
	Health     string
	Detail     string
	ObservedAt time.Time
}

// CatalogQueueProjectionConflict reports that a caller built a projection
// from a queue count that changed before the catalog transaction could commit.
type CatalogQueueProjectionConflict struct {
	SessionID  string
	QueueCount int
}

func (e *CatalogQueueProjectionConflict) Error() string {
	return fmt.Sprintf("catalog queue projection for %s is stale; current queue count is %d", e.SessionID, e.QueueCount)
}

// CatalogHostedRuntimeConflict reports that a caller built a projection that
// calls a Claude process the session row keeps on the host runtime a
// terminal one; the projection is rebuilt with RuntimeKind.
type CatalogHostedRuntimeConflict struct {
	SessionID   string
	RuntimeKind surface.RuntimeKind
}

func (e *CatalogHostedRuntimeConflict) Error() string {
	return fmt.Sprintf("catalog projection for %s names a runtime the session row keeps as %s", e.SessionID, e.RuntimeKind)
}

func validateHostedRuntimeTx(tx catalogQuerier, s surface.Session) error {
	var kept surface.RuntimeKind
	err := tx.QueryRow(`SELECT sessions.runtime_kind FROM sessions, (SELECT ? AS runtime_kind, ? AS pid, ? AS pid_identity) AS excluded WHERE sessions.id=? AND `+sessionKeepsHostedSQL, s.RuntimeKind, s.PID, s.PIDIdentity, s.ID).Scan(&kept)
	if err == sql.ErrNoRows {
		return nil
	}
	if err != nil {
		return err
	}
	return &CatalogHostedRuntimeConflict{SessionID: s.ID, RuntimeKind: kept}
}

func queueCountInProjection(raw []byte) (int, bool) {
	var projection struct {
		QueueCount *int `json:"queueCount"`
	}
	if err := json.Unmarshal(raw, &projection); err != nil {
		return 0, false
	}
	if projection.QueueCount == nil {
		return 0, false
	}
	return *projection.QueueCount, true
}

func queueCountInCatalogEvent(raw []byte) (int, bool) {
	var envelope struct {
		Session json.RawMessage `json:"session"`
	}
	if err := json.Unmarshal(raw, &envelope); err != nil {
		return 0, false
	}
	if len(envelope.Session) == 0 {
		return 0, false
	}
	return queueCountInProjection(envelope.Session)
}

// catalogQuerier is a write transaction or the read pool.
type catalogQuerier interface {
	Query(query string, args ...any) (*sql.Rows, error)
	QueryRow(query string, args ...any) *sql.Row
}

func queueCountTx(tx catalogQuerier, sessionID string) (int, error) {
	var count int
	err := tx.QueryRow(`SELECT COUNT(*) FROM message_queue WHERE session_id=? AND status IN ('pending','inflight')`, sessionID).Scan(&count)
	return count, err
}

func validateQueueProjectionTx(tx catalogQuerier, sessionID string, fingerprint, eventPayload []byte) error {
	count, err := queueCountTx(tx, sessionID)
	if err != nil {
		return err
	}
	projected, present := queueCountInProjection(fingerprint)
	if present && projected != count {
		return &CatalogQueueProjectionConflict{SessionID: sessionID, QueueCount: count}
	}
	if len(eventPayload) > 0 {
		projected, present = queueCountInCatalogEvent(eventPayload)
		if present && projected != count {
			return &CatalogQueueProjectionConflict{SessionID: sessionID, QueueCount: count}
		}
	}
	return nil
}

func (r *Registry) RecordCatalogSurface(state CatalogSurfaceState, event CatalogEvent) (CatalogEvent, bool, error) {
	if state.Surface == "" || state.Health == "" {
		return CatalogEvent{}, false, fmt.Errorf("catalog surface and health are required")
	}
	if state.ObservedAt.IsZero() {
		state.ObservedAt = time.Now().UTC()
	}
	tx, err := r.db.Begin()
	if err != nil {
		return CatalogEvent{}, false, err
	}
	defer tx.Rollback()
	var priorHealth, priorDetail string
	err = tx.QueryRow(`SELECT health,detail FROM catalog_surfaces WHERE surface=?`, string(state.Surface)).Scan(&priorHealth, &priorDetail)
	if err != nil && err != sql.ErrNoRows {
		return CatalogEvent{}, false, err
	}
	changed := err == sql.ErrNoRows || priorHealth != state.Health || priorDetail != state.Detail
	observedAt := formatTimestamp(state.ObservedAt)
	if _, err := tx.Exec(`INSERT INTO catalog_surfaces(surface,health,detail,observed_at) VALUES(?,?,?,?) ON CONFLICT(surface) DO UPDATE SET health=excluded.health,detail=excluded.detail,observed_at=excluded.observed_at`, string(state.Surface), state.Health, state.Detail, observedAt); err != nil {
		return CatalogEvent{}, false, err
	}
	if !changed {
		if err := tx.Commit(); err != nil {
			return CatalogEvent{}, false, err
		}
		return CatalogEvent{}, false, nil
	}
	event.DedupeKey = event.DedupeKey + ":" + observedAt
	persisted, created, err := r.AppendCatalogEventTx(tx, event)
	if err != nil {
		return CatalogEvent{}, false, err
	}
	if err := tx.Commit(); err != nil {
		return CatalogEvent{}, false, err
	}
	return persisted, created, nil
}

// RetainCatalogSurfaces drops the health rows of surfaces this host no longer
// registers, so a removed surface does not report its last health forever.
func (r *Registry) RetainCatalogSurfaces(kinds []surface.SurfaceKind) error {
	query := `DELETE FROM catalog_surfaces`
	args := make([]any, 0, len(kinds))
	if len(kinds) > 0 {
		query += ` WHERE surface NOT IN (?` + strings.Repeat(",?", len(kinds)-1) + `)`
		for _, kind := range kinds {
			args = append(args, string(kind))
		}
	}
	_, err := r.db.Exec(query, args...)
	return err
}

func (r *Registry) RecordCatalogSession(state CatalogSessionState, event CatalogEvent) (CatalogEvent, bool, error) {
	if state.Session.ID == "" {
		return CatalogEvent{}, false, fmt.Errorf("catalog session id is required")
	}
	if state.ProjectionFingerprint == "" {
		return CatalogEvent{}, false, fmt.Errorf("catalog session projection fingerprint is required")
	}
	if !json.Valid(state.Project) || !json.Valid(state.Checkout) {
		return CatalogEvent{}, false, fmt.Errorf("catalog identity must be JSON")
	}
	if state.ObservedAt.IsZero() {
		state.ObservedAt = time.Now().UTC()
	} else {
		state.ObservedAt = state.ObservedAt.UTC()
	}
	if unchanged, err := r.catalogSessionUnchanged(state, event); err != nil || unchanged {
		return CatalogEvent{}, false, err
	}
	tx, err := r.db.Begin()
	if err != nil {
		return CatalogEvent{}, false, err
	}
	defer tx.Rollback()
	var owner string
	if err := tx.QueryRow(`SELECT host_id FROM sessions WHERE id=?`, state.Session.ID).Scan(&owner); err != nil && err != sql.ErrNoRows {
		return CatalogEvent{}, false, err
	}
	if owner != "" {
		return CatalogEvent{}, false, SessionOwnedError{SessionID: state.Session.ID, HostID: owner}
	}
	if err := validateQueueProjectionTx(tx, state.Session.ID, []byte(state.ProjectionFingerprint), event.Payload); err != nil {
		return CatalogEvent{}, false, err
	}
	if state.Update == nil || state.Update.Owns&sessionRuntimeKindField != 0 {
		if err := validateHostedRuntimeTx(tx, state.Session); err != nil {
			return CatalogEvent{}, false, err
		}
	}
	prior, err := readCatalogSessionPrior(tx, state.Session.ID)
	if err != nil {
		return CatalogEvent{}, false, err
	}
	priorGeneration := prior.generation
	changed := prior.changedBy(state)
	if unchanged, err := prior.unchangedBy(tx, state); err != nil {
		return CatalogEvent{}, false, err
	} else if unchanged {
		return CatalogEvent{}, false, tx.Commit()
	}
	if changed {
		if priorGeneration, err = nextProjectionGenerationTx(tx); err != nil {
			return CatalogEvent{}, false, err
		}
	}
	staysRetired, err := catalogRowStaysRetiredTx(tx, state.Session)
	if err != nil {
		return CatalogEvent{}, false, err
	}
	if state.Update != nil {
		if err := updateSessionTx(tx, state.Session, *state.Update); err != nil {
			return CatalogEvent{}, false, err
		}
	} else if _, err := registerSessionTx(tx, state.Session); err != nil {
		return CatalogEvent{}, false, err
	}
	waitingOn := []byte{}
	if state.Session.WaitingOn != nil {
		if waitingOn, err = json.Marshal(state.Session.WaitingOn); err != nil {
			return CatalogEvent{}, false, err
		}
	}
	background, err := encodeCatalogBackground(state.Session.BackgroundTasks)
	if err != nil {
		return CatalogEvent{}, false, err
	}
	usageLimit, err := encodeCatalogUsageLimit(state.Session.UsageLimit)
	if err != nil {
		return CatalogEvent{}, false, err
	}
	turnStop, err := encodeCatalogTurnStop(state.Session.TurnStop)
	if err != nil {
		return CatalogEvent{}, false, err
	}
	settings, err := encodeCatalogSettings(state.Session.Settings)
	if err != nil {
		return CatalogEvent{}, false, err
	}
	if _, err := tx.Exec(`INSERT INTO catalog_sessions(session_id,host_project,checkout,unavailable_reason,observed_at,projection_fingerprint,projection_generation,discovery_failures,waiting_on,background_tasks,usage_limit,turn_stop,settings)
		VALUES(?,?,?,?,?,?,?,0,?,?,?,?,?) ON CONFLICT(session_id) DO UPDATE SET host_project=excluded.host_project,
		checkout=excluded.checkout, unavailable_reason=excluded.unavailable_reason, observed_at=excluded.observed_at, misses=0, retired=CASE WHEN ? THEN catalog_sessions.retired ELSE 0 END,
		projection_fingerprint=excluded.projection_fingerprint, projection_generation=excluded.projection_generation, discovery_failures=0, waiting_on=excluded.waiting_on, background_tasks=excluded.background_tasks, usage_limit=excluded.usage_limit, turn_stop=excluded.turn_stop, settings=excluded.settings`,
		state.Session.ID, []byte(state.Project), []byte(state.Checkout), state.UnavailableReason, formatTimestamp(state.ObservedAt), state.ProjectionFingerprint, priorGeneration, waitingOn, background, usageLimit, turnStop, settings, staysRetired); err != nil {
		return CatalogEvent{}, false, err
	}
	if len(event.Payload) > 0 {
		var envelope map[string]any
		if err := json.Unmarshal(event.Payload, &envelope); err == nil {
			if session, ok := envelope["session"].(map[string]any); ok {
				session["freshness"] = CatalogFreshness{Generation: uint64(priorGeneration), ObservedAt: state.ObservedAt, Stale: false}
				delete(envelope, catalogChangedKey)
				if changes, known := prior.changesFrom(state.ProjectionFingerprint, state.Project, state.Checkout, state.UnavailableReason); known {
					envelope[catalogChangedKey] = changes
				}
				if encoded, err := json.Marshal(envelope); err == nil {
					event.Payload = encoded
				}
			}
		}
	}
	if !changed {
		if err := tx.Commit(); err != nil {
			return CatalogEvent{}, false, err
		}
		return CatalogEvent{}, false, nil
	}
	if replaced := projectionID(prior.fingerprint, state.Session.ID); prior.found && replaced != projectionID(state.ProjectionFingerprint, state.Session.ID) {
		payload, err := json.Marshal(map[string]string{"sessionId": replaced, "reason": "moved_here", "rekeyedTo": state.Session.ID})
		if err != nil {
			return CatalogEvent{}, false, err
		}
		if _, _, err := r.AppendCatalogEventTx(tx, CatalogEvent{DedupeKey: fmt.Sprintf("session.removed:%s:%d", replaced, priorGeneration), Type: "session.removed", EntityID: replaced, Payload: payload}); err != nil {
			return CatalogEvent{}, false, err
		}
	}
	event.DedupeKey = fmt.Sprintf("%s:%d", event.DedupeKey, priorGeneration)
	persisted, created, err := r.AppendCatalogEventTx(tx, event)
	if err != nil {
		return CatalogEvent{}, false, err
	}
	if err := tx.Commit(); err != nil {
		return CatalogEvent{}, false, err
	}
	return persisted, created, nil
}

// catalogSessionUnchanged answers from the read pool whether recording the
// state would change nothing, so an unchanged observation takes no write lock.
// RecordCatalogSession checks again inside its transaction.
func (r *Registry) catalogSessionUnchanged(state CatalogSessionState, event CatalogEvent) (bool, error) {
	if err := validateQueueProjectionTx(r.read, state.Session.ID, []byte(state.ProjectionFingerprint), event.Payload); err != nil {
		return false, err
	}
	prior, err := readCatalogSessionPrior(r.read, state.Session.ID)
	if err != nil {
		return false, err
	}
	return prior.unchangedBy(r.read, state)
}

type catalogSessionPrior struct {
	found, retired               bool
	fingerprint, unavailable     string
	project, checkout            []byte
	generation, misses, failures int64
}

func readCatalogSessionPrior(q catalogQuerier, sessionID string) (catalogSessionPrior, error) {
	var prior catalogSessionPrior
	err := q.QueryRow(`SELECT projection_fingerprint,projection_generation,misses,discovery_failures,host_project,checkout,unavailable_reason,retired FROM catalog_sessions WHERE session_id=?`, sessionID).Scan(&prior.fingerprint, &prior.generation, &prior.misses, &prior.failures, &prior.project, &prior.checkout, &prior.unavailable, &prior.retired)
	if err == sql.ErrNoRows {
		return catalogSessionPrior{}, nil
	}
	prior.found = err == nil
	return prior, err
}

// changedBy reports whether the state's projection differs from the stored
// row or the row is marked stale, which requires a new generation.
func (p catalogSessionPrior) changedBy(state CatalogSessionState) bool {
	return !p.found || !SameProjection(p.fingerprint, state.ProjectionFingerprint) || p.misses > 0 || p.failures > 0
}

func (p catalogSessionPrior) unchangedBy(q catalogQuerier, state CatalogSessionState) (bool, error) {
	if p.changedBy(state) || string(p.project) != string(state.Project) || string(p.checkout) != string(state.Checkout) || p.unavailable != state.UnavailableReason {
		return false, nil
	}
	return sessionRowMatchesTx(q, state.Session)
}

// A retired row comes back through the sessions_unretire and current
// triggers, or with new activity; any other change keeps it retired.
func catalogRowStaysRetiredTx(tx *sql.Tx, s surface.Session) (bool, error) {
	var lastActiveMS int64
	err := tx.QueryRow(`SELECT last_active_ms FROM sessions WHERE id=?`, s.ID).Scan(&lastActiveMS)
	if err == sql.ErrNoRows {
		return false, nil
	}
	if err != nil {
		return false, err
	}
	return s.LastActive.IsZero() || s.LastActive.UnixMilli() <= lastActiveMS, nil
}

// Naming pid>0 lets the planner use the partial sessions_pid index.
const claudePIDAttachedElsewhereSQL = `SELECT EXISTS(SELECT 1 FROM sessions WHERE surface=? AND pid=? AND pid>0 AND id<>?)`

// sessionRowMatchesTx reports whether registering the session would leave its
// stored session and runtime rows unchanged, so an unchanged catalog
// observation needs no write.
func sessionRowMatchesTx(tx catalogQuerier, s surface.Session) (bool, error) {
	var unchanged bool
	err := tx.QueryRow(sessionUnchangedSQL, sessionWriteValues(s)...).Scan(&unchanged)
	if err == sql.ErrNoRows {
		return false, nil
	}
	if err != nil || !unchanged {
		return false, err
	}
	if s.Runtime != nil {
		location, err := json.Marshal(s.Runtime.Location)
		if err != nil {
			return false, err
		}
		var launcher string
		var storedLocation []byte
		var focusable int
		err = tx.QueryRow(`SELECT runtime_launcher,runtime_location,runtime_focusable FROM session_runtime WHERE session_id=?`, s.ID).Scan(&launcher, &storedLocation, &focusable)
		if err == sql.ErrNoRows {
			return false, nil
		}
		if err != nil {
			return false, err
		}
		if launcher != string(s.Runtime.Launcher) || string(storedLocation) != string(location) || focusable != b2i(s.Runtime.Focusable) {
			return false, nil
		}
	}
	if s.Surface == surface.KindClaude && s.PID > 0 {
		var attachedElsewhere bool
		if err := tx.QueryRow(claudePIDAttachedElsewhereSQL, string(surface.KindClaude), s.PID, s.ID).Scan(&attachedElsewhere); err != nil || attachedElsewhere {
			return false, err
		}
	}
	return true, nil
}

// MarkCatalogDiscoveryFailure preserves the last discovered rows while making
// the failed observation visible to snapshot readers and catalog subscribers.
// Only a row that turns stale here publishes an event; a row that is already
// stale has nothing new to show, so a repeated failure only counts it.
func (r *Registry) MarkCatalogDiscoveryFailure(kind surface.SurfaceKind) ([]CatalogEvent, error) {
	if kind == "" {
		return nil, fmt.Errorf("catalog discovery failure surface is required")
	}
	tx, err := r.db.Begin()
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()
	if _, err := tx.Exec(`UPDATE catalog_sessions SET misses=0,discovery_failures=discovery_failures+1 WHERE retired=0 AND (misses>0 OR discovery_failures>0) AND session_id IN (SELECT id FROM sessions WHERE surface=? AND host_id='')`, string(kind)); err != nil {
		return nil, err
	}
	rows, err := tx.Query(`SELECT cs.session_id,cs.projection_fingerprint,cs.projection_generation,cs.observed_at,s.surface,s.name,s.cwd,s.status FROM catalog_sessions cs JOIN sessions s ON s.id=cs.session_id WHERE cs.retired=0 AND s.surface=? AND s.host_id='' AND cs.misses=0 AND cs.discovery_failures=0`, string(kind))
	if err != nil {
		return nil, err
	}
	type failedRow struct {
		id, fingerprint string
		generation      int64
		observedAt      string
		surface         string
		name, cwd       string
		status          string
	}
	failed, err := appendRows(nil, rows, func(scanner rowScanner) (failedRow, error) {
		var row failedRow
		err := scanner.Scan(&row.id, &row.fingerprint, &row.generation, &row.observedAt, &row.surface, &row.name, &row.cwd, &row.status)
		return row, err
	})
	if err != nil {
		return nil, err
	}
	events := make([]CatalogEvent, 0, len(failed))
	for _, row := range failed {
		generation, err := nextProjectionGenerationTx(tx)
		if err != nil {
			return nil, err
		}
		if _, err := tx.Exec(`UPDATE catalog_sessions SET discovery_failures=1,projection_generation=? WHERE session_id=?`, generation, row.id); err != nil {
			return nil, err
		}
		lastObserved, err := parseTimestamp(row.observedAt)
		if err != nil {
			return nil, fmt.Errorf("parse catalog observation: %w", err)
		}
		var session map[string]any
		if err := json.Unmarshal([]byte(row.fingerprint), &session); err != nil {
			session = map[string]any{"id": row.id, "surface": row.surface, "name": row.name, "cwd": row.cwd, "status": row.status}
		}
		session["freshness"] = CatalogFreshness{Generation: uint64(generation), ObservedAt: lastObserved, Stale: true}
		envelope, err := json.Marshal(map[string]any{"session": session})
		if err != nil {
			return nil, err
		}
		event, created, err := r.AppendCatalogEventTx(tx, CatalogEvent{DedupeKey: fmt.Sprintf("session.upserted:%s:%d", row.id, generation), Type: "session.upserted", EntityID: row.id, Payload: envelope})
		if err != nil {
			return nil, err
		}
		if created {
			events = append(events, event)
		}
	}
	if err := tx.Commit(); err != nil {
		return nil, err
	}
	return events, nil
}

func (r *Registry) UpdateCatalogSessionProjection(sessionID, priorFingerprint, nextFingerprint string) (CatalogEvent, bool, error) {
	return r.updateCatalogSessionProjection(sessionID, priorFingerprint, nextFingerprint, nil, nil)
}

// ReidentifyCatalogSession moves a row to another project without observing
// the session, so its freshness and misses stay as the last pass left them.
// It reports false, writing nothing, when the row's projection is no longer
// priorFingerprint.
func (r *Registry) ReidentifyCatalogSession(sessionID, priorFingerprint, nextFingerprint string, project, checkout json.RawMessage) (bool, error) {
	if !json.Valid(project) || !json.Valid(checkout) {
		return false, fmt.Errorf("catalog identity must be JSON")
	}
	event, _, err := r.updateCatalogSessionProjection(sessionID, priorFingerprint, nextFingerprint, project, checkout)
	return event.Type != "", err
}

func (r *Registry) updateCatalogSessionProjection(sessionID, priorFingerprint, nextFingerprint string, project, checkout json.RawMessage) (CatalogEvent, bool, error) {
	if sessionID == "" || nextFingerprint == "" {
		return CatalogEvent{}, false, fmt.Errorf("catalog session id and projection fingerprint are required")
	}
	var session map[string]any
	if err := json.Unmarshal([]byte(nextFingerprint), &session); err != nil {
		return CatalogEvent{}, false, fmt.Errorf("catalog projection fingerprint must be a JSON object: %w", err)
	}
	if err := validateQueueProjectionTx(r.read, sessionID, []byte(nextFingerprint), nil); err != nil {
		return CatalogEvent{}, false, err
	}
	if prior, err := readCatalogSessionPrior(r.read, sessionID); err != nil {
		return CatalogEvent{}, false, err
	} else if !prior.found || prior.fingerprint != priorFingerprint || SameProjection(prior.fingerprint, nextFingerprint) {
		return CatalogEvent{}, false, nil
	}
	tx, err := r.db.Begin()
	if err != nil {
		return CatalogEvent{}, false, err
	}
	defer tx.Rollback()
	if err := validateQueueProjectionTx(tx, sessionID, []byte(nextFingerprint), nil); err != nil {
		return CatalogEvent{}, false, err
	}
	var fingerprint, observedAt string
	var generation, misses, discoveryFailures int64
	err = tx.QueryRow(`SELECT projection_fingerprint,projection_generation,misses,discovery_failures,observed_at FROM catalog_sessions WHERE session_id=?`, sessionID).Scan(&fingerprint, &generation, &misses, &discoveryFailures, &observedAt)
	if err == sql.ErrNoRows || (err == nil && (fingerprint != priorFingerprint || SameProjection(fingerprint, nextFingerprint))) {
		return CatalogEvent{}, false, nil
	}
	if err != nil {
		return CatalogEvent{}, false, err
	}
	lastObserved, err := parseTimestamp(observedAt)
	if err != nil {
		return CatalogEvent{}, false, fmt.Errorf("parse catalog observation: %w", err)
	}
	if generation, err = nextProjectionGenerationTx(tx); err != nil {
		return CatalogEvent{}, false, err
	}
	if _, err := tx.Exec(`UPDATE catalog_sessions SET projection_fingerprint=?,projection_generation=? WHERE session_id=?`, nextFingerprint, generation, sessionID); err != nil {
		return CatalogEvent{}, false, err
	}
	if project != nil {
		if _, err := tx.Exec(`UPDATE catalog_sessions SET host_project=?,checkout=? WHERE session_id=?`, []byte(project), []byte(checkout), sessionID); err != nil {
			return CatalogEvent{}, false, err
		}
	}
	session["observedAt"] = lastObserved
	session["freshness"] = CatalogFreshness{Generation: uint64(generation), ObservedAt: lastObserved, Stale: misses > 0 || discoveryFailures > 0}
	envelope, err := json.Marshal(map[string]any{"session": session})
	if err != nil {
		return CatalogEvent{}, false, err
	}
	event, created, err := r.AppendCatalogEventTx(tx, CatalogEvent{DedupeKey: fmt.Sprintf("session.upserted:%s:%d", sessionID, generation), Type: "session.upserted", EntityID: sessionID, Payload: envelope})
	if err != nil {
		return CatalogEvent{}, false, err
	}
	if err := tx.Commit(); err != nil {
		return CatalogEvent{}, false, err
	}
	return event, created, nil
}

// RecordCatalogDiscovery closes one successful discovery pass of a surface in
// a single transaction. Every session the pass saw keeps a fresh row, so its
// observed_at advances to the pass observation time without rewriting the
// row's projection. When the listing is complete, rows it omitted count a miss
// and are removed once they reach the threshold.
func (r *Registry) RecordCatalogDiscovery(kind surface.SurfaceKind, seen map[string]struct{}, observedAt time.Time, complete bool, threshold int) ([]CatalogEvent, error) {
	return r.recordCatalogDiscovery(kind, seen, observedAt, complete, threshold, false, nil)
}

// An omitted row stays until gone says its conversation can't be resumed.
func (r *Registry) RecordEndedCatalogDiscovery(kind surface.SurfaceKind, seen map[string]struct{}, observedAt time.Time, threshold int, gone map[string]struct{}) ([]CatalogEvent, error) {
	return r.recordCatalogDiscovery(kind, seen, observedAt, true, threshold, true, gone)
}

// movingSessions are the conversations a move out of this host still holds.
const movingSessions = `SELECT conversation FROM session_moves WHERE role='out' AND state IN ('preparing','sent')`

func (r *Registry) recordCatalogDiscovery(kind surface.SurfaceKind, seen map[string]struct{}, observedAt time.Time, complete bool, threshold int, keeping bool, gone map[string]struct{}) ([]CatalogEvent, error) {
	if threshold < 1 {
		return nil, fmt.Errorf("catalog omission threshold must be positive")
	}
	if observedAt.IsZero() {
		return nil, fmt.Errorf("catalog discovery observation time is required")
	}
	ids := make([]string, 0, len(seen))
	for id := range seen {
		ids = append(ids, id)
	}
	encodedIDs, err := json.Marshal(ids)
	if err != nil {
		return nil, err
	}
	tx, err := r.db.Begin()
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()
	if _, err := tx.Exec(`UPDATE catalog_sessions SET observed_at=? WHERE session_id IN (SELECT value FROM json_each(?)) AND misses=0 AND discovery_failures=0`, formatTimestamp(observedAt), string(encodedIDs)); err != nil {
		return nil, err
	}
	if !complete {
		return nil, tx.Commit()
	}
	goneIDs := make([]string, 0, len(gone))
	for id := range gone {
		goneIDs = append(goneIDs, id)
	}
	encodedGone, err := json.Marshal(goneIDs)
	if err != nil {
		return nil, err
	}
	// A move archives the conversation before it hands it over, so a pass
	// misses a moving session without it having gone.
	rows, err := tx.Query(`SELECT cs.session_id,cs.observed_at,cs.misses FROM catalog_sessions cs INDEXED BY catalog_sessions_unretired JOIN sessions s ON s.id=cs.session_id WHERE cs.retired=0 AND s.surface=?1 AND s.host_id='' AND cs.session_id NOT IN (`+movingSessions+`)
		UNION ALL SELECT cs.session_id,cs.observed_at,cs.misses FROM catalog_sessions cs JOIN sessions s ON s.id=cs.session_id WHERE cs.retired=1 AND s.surface=?1 AND s.host_id='' AND cs.session_id IN (SELECT value FROM json_each(?2)) AND cs.session_id NOT IN (`+movingSessions+`)`, string(kind), string(encodedGone))
	if err != nil {
		return nil, err
	}
	deferred := []struct {
		id, observedAt string
		misses         int
	}{}
	for rows.Next() {
		var item struct {
			id, observedAt string
			misses         int
		}
		if err := rows.Scan(&item.id, &item.observedAt, &item.misses); err != nil {
			rows.Close()
			return nil, err
		}
		if _, present := seen[item.id]; !present {
			deferred = append(deferred, item)
		}
	}
	if err := rows.Close(); err != nil {
		return nil, err
	}
	events := []CatalogEvent{}
	for _, item := range deferred {
		misses := item.misses + 1
		_, isGone := gone[item.id]
		var archived bool
		if err := tx.QueryRow(`SELECT EXISTS(SELECT 1 FROM session_archive WHERE session_id=?)`, item.id).Scan(&archived); err != nil {
			return nil, err
		}
		// The archive listing reads catalog rows, so an archived session stays
		// retired there rather than removed once its conversation is gone.
		if misses < threshold || keeping && !isGone || archived {
			if item.misses >= threshold {
				continue
			}
			if _, err := tx.Exec(`UPDATE catalog_sessions SET misses=? WHERE session_id=?`, misses, item.id); err != nil {
				return nil, err
			}
			event, created, err := r.retireUnobservedSessionTx(tx, item.id, observedAt)
			if err != nil {
				return nil, err
			}
			if created {
				events = append(events, event)
			}
			continue
		}
		var fingerprint string
		if err := tx.QueryRow(`SELECT projection_fingerprint FROM catalog_sessions WHERE session_id=?`, item.id).Scan(&fingerprint); err != nil {
			return nil, err
		}
		entity := projectionID(fingerprint, item.id)
		payload, err := json.Marshal(map[string]string{"sessionId": entity, "surface": string(kind), "reason": "omitted_from_successful_discovery"})
		if err != nil {
			return nil, err
		}
		event, created, err := r.AppendCatalogEventTx(tx, CatalogEvent{DedupeKey: "session.removed:" + item.id + ":" + item.observedAt, Type: "session.removed", EntityID: entity, Payload: payload})
		if err != nil {
			return nil, err
		}
		if _, err := tx.Exec(`DELETE FROM catalog_sessions WHERE session_id=?`, item.id); err != nil {
			return nil, err
		}
		if kind == surface.KindClaude {
			if err := deleteUnheldClaudeSessionTx(tx, item.id); err != nil {
				return nil, err
			}
		}
		if created {
			events = append(events, event)
		}
	}
	if err := retireCatalogRowsTx(tx, kind, threshold, observedAt); err != nil {
		return nil, err
	}
	if err := tx.Commit(); err != nil {
		return nil, err
	}
	return events, nil
}

// retireUnobservedSessionTx records that a successful discovery pass did not
// report the session: it is offline, no longer open, and current only while
// messages are queued for it.
func (r *Registry) retireUnobservedSessionTx(tx *sql.Tx, sessionID string, now time.Time) (CatalogEvent, bool, error) {
	var fingerprint, observedAt string
	var generation int64
	if err := tx.QueryRow(`SELECT projection_fingerprint,projection_generation,observed_at FROM catalog_sessions WHERE session_id=?`, sessionID).Scan(&fingerprint, &generation, &observedAt); err != nil {
		return CatalogEvent{}, false, err
	}
	if _, err := tx.Exec(`UPDATE sessions SET status=?,ended=1 WHERE id=?`, string(surface.StatusOffline), sessionID); err != nil {
		return CatalogEvent{}, false, err
	}
	var session map[string]any
	decoder := json.NewDecoder(strings.NewReader(fingerprint))
	decoder.UseNumber()
	if decoder.Decode(&session) != nil || session == nil {
		return CatalogEvent{}, false, nil
	}
	queueCount, err := queueCountTx(tx, sessionID)
	if err != nil {
		return CatalogEvent{}, false, err
	}
	lead, err := leadSessionTx(tx, sessionID)
	if err != nil {
		return CatalogEvent{}, false, err
	}
	current, reason := surface.UnobservedPresence(queueCount, lead)
	session["status"] = surface.StatusOffline
	session["open"] = false
	session["queueCount"] = queueCount
	session["current"] = current
	delete(session, "currentReason")
	delete(session, "waitingOn")
	delete(session, "backgroundTasks")
	delete(session, "usageLimit")
	delete(session, "turnStop")
	delete(session, "settings")
	delete(session, "activity")
	delete(session, "plan")
	delete(session, "holders")
	if reason != "" {
		session["currentReason"] = reason
	}
	next, err := json.Marshal(session)
	if err != nil {
		return CatalogEvent{}, false, err
	}
	if SameProjection(string(next), fingerprint) {
		return CatalogEvent{}, false, nil
	}
	lastObserved, err := parseTimestamp(observedAt)
	if err != nil {
		return CatalogEvent{}, false, fmt.Errorf("parse catalog observation: %w", err)
	}
	if generation, err = nextProjectionGenerationTx(tx); err != nil {
		return CatalogEvent{}, false, err
	}
	if _, err := tx.Exec(`UPDATE catalog_sessions SET projection_fingerprint=?,projection_generation=?,waiting_on=?,background_tasks=?,usage_limit=?,turn_stop=?,settings=? WHERE session_id=?`, string(next), generation, []byte{}, []byte{}, []byte{}, []byte{}, []byte{}, sessionID); err != nil {
		return CatalogEvent{}, false, err
	}
	session["observedAt"] = lastObserved
	session["freshness"] = CatalogFreshness{Generation: uint64(generation), ObservedAt: lastObserved, Stale: true}
	envelope, err := json.Marshal(map[string]any{"session": session})
	if err != nil {
		return CatalogEvent{}, false, err
	}
	return r.AppendCatalogEventTx(tx, CatalogEvent{DedupeKey: fmt.Sprintf("session.upserted:%s:%d", sessionID, generation), Type: "session.upserted", EntityID: projectionID(fingerprint, sessionID), Payload: envelope})
}

// CatalogProjectionFingerprint returns the committed projection of one
// catalog session, the same row CatalogSnapshot serves.
// CatalogSessionProject returns the project last stored for a session; found
// is false when discovery has not recorded the session yet.
func (r *Registry) CatalogSessionProject(sessionID string) (project json.RawMessage, found bool, err error) {
	err = r.read.QueryRow(`SELECT host_project FROM catalog_sessions WHERE session_id=?`, sessionID).Scan(&project)
	if err == sql.ErrNoRows {
		return nil, false, nil
	}
	return project, err == nil, err
}

// A paired host's checkout is stored under its host-qualified local id.
func (r *Registry) CatalogCheckoutProject(localID string) (json.RawMessage, error) {
	var project []byte
	err := r.read.QueryRow(`SELECT host_project FROM catalog_sessions WHERE json_extract(host_project,'$.localId')=? ORDER BY observed_at DESC LIMIT 1`, localID).Scan(&project)
	if err == sql.ErrNoRows {
		return nil, nil
	}
	return project, err
}

type CatalogProjectSighting struct {
	Remote  bool
	Project json.RawMessage
}

// CatalogProjectSightings is every project a session here or on a paired
// host recorded, newest first.
func (r *Registry) CatalogProjectSightings() ([]CatalogProjectSighting, error) {
	rows, err := r.read.Query(`SELECT s.host_id<>'',cs.host_project FROM catalog_sessions cs JOIN sessions s ON s.id=cs.session_id
		WHERE json_valid(cs.host_project) ORDER BY cs.observed_at DESC`)
	if err != nil {
		return nil, err
	}
	return appendRows(nil, rows, func(row rowScanner) (CatalogProjectSighting, error) {
		var sighting CatalogProjectSighting
		var project []byte
		err := row.Scan(&sighting.Remote, &project)
		sighting.Project = project
		return sighting, err
	})
}

// CatalogLocalProjects reads each distinct project this host's sessions
// recorded under projectID, matched by its id or its local id.
func (r *Registry) CatalogLocalProjects(projectID string) ([]json.RawMessage, error) {
	rows, err := r.read.Query(`SELECT cs.host_project FROM catalog_sessions cs JOIN sessions s ON s.id=cs.session_id
		WHERE s.host_id='' AND (json_extract(cs.host_project,'$.id')=? OR json_extract(cs.host_project,'$.localId')=?)
		GROUP BY json_extract(cs.host_project,'$.localId')`, projectID, projectID)
	if err != nil {
		return nil, err
	}
	return appendRows(nil, rows, func(row rowScanner) (json.RawMessage, error) {
		var project []byte
		err := row.Scan(&project)
		return project, err
	})
}

// CatalogProjectHosts lists the paired hosts whose mirrored sessions belong
// to the project.
func (r *Registry) CatalogProjectHosts(projectID string) ([]string, error) {
	return queryRows(r.read, nil, scanString, `SELECT DISTINCT s.host_id FROM catalog_sessions cs JOIN sessions s ON s.id=cs.session_id WHERE s.host_id<>'' AND json_extract(cs.host_project,'$.id')=? ORDER BY s.host_id`, projectID)
}

func (r *Registry) CatalogProjectionFingerprint(sessionID string) (string, bool, error) {
	var fingerprint string
	err := r.read.QueryRow(`SELECT cs.projection_fingerprint FROM catalog_sessions cs JOIN sessions s ON s.id=cs.session_id WHERE cs.session_id=?`, sessionID).Scan(&fingerprint)
	if err == sql.ErrNoRows {
		return "", false, nil
	}
	if err != nil {
		return "", false, err
	}
	return fingerprint, true, nil
}

var catalogSessionColumns = `s.host_id,` + sessionColumnsSQL(`s.status`) + `,cs.host_project,cs.checkout,cs.unavailable_reason,cs.observed_at,cs.projection_fingerprint,cs.projection_generation,cs.misses,cs.discovery_failures,s.registered_at`

const catalogSessionFrom = ` FROM catalog_sessions cs JOIN sessions s ON s.id=cs.session_id LEFT JOIN session_runtime sr ON sr.session_id=s.id`

var catalogSessionSelect = `SELECT ` + catalogSessionColumns + catalogSessionFrom

const catalogSnapshotOrder = `
		ORDER BY s.last_active_ms DESC,s.updated_at DESC,s.id`

var catalogSnapshotQuery = catalogSessionSelect + ` WHERE +s.id IN (SELECT session_id FROM catalog_sessions INDEXED BY catalog_sessions_unretired WHERE retired=0)` + catalogSnapshotOrder

func (r *Registry) CatalogSnapshot() (CatalogSnapshot, error) {
	var projects []CatalogRetiredProject
	readProjects := func(tx catalogQuerier) (err error) {
		projects, err = r.catalogRetiredProjects(tx)
		return err
	}
	snapshot, err := r.catalogSnapshot(catalogSnapshotQuery, nil, catalogCurrentListingTx, readProjects)
	snapshot.RetiredProjects = projects
	return snapshot, err
}

// A nil retiredAfter asks for every retired row, as a peer's first sync does.
func (r *Registry) CatalogMirrorSnapshot(retiredAfter *int64) (CatalogSnapshot, CatalogMirrorRetired, error) {
	var retired CatalogMirrorRetired
	readRetired := func(tx catalogQuerier) (err error) {
		retired, err = catalogMirrorRetiredTx(tx)
		return err
	}
	if retiredAfter == nil {
		snapshot, err := r.catalogSnapshot(catalogSessionSelect+catalogSnapshotOrder, nil, catalogListingTx, readRetired)
		return snapshot, retired, err
	}
	snapshot, err := r.catalogSnapshot(catalogSessionSelect+` WHERE cs.retired=0 OR cs.projection_generation>?`+catalogSnapshotOrder, []any{*retiredAfter}, catalogCurrentListingTx, readRetired)
	return snapshot, retired, err
}

func (r *Registry) catalogSnapshot(query string, args []any, listing func(catalogQuerier) (CatalogListing, error), also func(catalogQuerier) error) (CatalogSnapshot, error) {
	tx, err := r.read.Begin()
	if err != nil {
		return CatalogSnapshot{}, err
	}
	defer tx.Rollback()
	if also != nil {
		if err := also(tx); err != nil {
			return CatalogSnapshot{}, err
		}
	}
	epoch, err := catalogHostEpochTx(tx, false)
	if err != nil {
		return CatalogSnapshot{}, err
	}
	var latest sql.NullInt64
	if err := tx.QueryRow(`SELECT MAX(seq) FROM catalog_events`).Scan(&latest); err != nil {
		return CatalogSnapshot{}, err
	}
	rows, err := tx.Query(query, args...)
	if err != nil {
		return CatalogSnapshot{}, err
	}
	defer rows.Close()
	snapshot := CatalogSnapshot{HostEpoch: epoch, Surfaces: []CatalogSurfaceState{}}
	if latest.Valid {
		if latest.Int64 < 0 {
			return CatalogSnapshot{}, fmt.Errorf("invalid catalog sequence")
		}
		snapshot.CatalogSeq = uint64(latest.Int64)
	}
	if snapshot.Sessions, err = appendRows([]CatalogSessionState{}, rows, scanCatalogSession); err != nil {
		return CatalogSnapshot{}, err
	}
	surfaces, err := catalogSurfaces(tx)
	if err != nil {
		return CatalogSnapshot{}, err
	}
	snapshot.Surfaces = surfaces
	if snapshot.Listing, err = listing(tx); err != nil {
		return CatalogSnapshot{}, err
	}
	if err := tx.Commit(); err != nil {
		return CatalogSnapshot{}, err
	}
	return snapshot, nil
}

// CatalogActiveSessions returns the catalog's sessions that are working, or
// not offline and either active since the given time or an agent identity,
// which stays reachable however long it is quiet, newest first. It reads only
// those rows, so a caller that needs no other session skips the full snapshot.
func (r *Registry) CatalogActiveSessions(since time.Time) ([]CatalogSessionState, error) {
	// Activity is stored in whole milliseconds, so the first one at or after
	// since is the bound.
	sinceMS := since.UnixMilli()
	if since.After(time.UnixMilli(sinceMS)) {
		sinceMS++
	}
	rows, err := r.read.Query(catalogSessionSelect+`
		WHERE s.status=? OR (s.status<>? AND (s.last_active_ms>=? OR s.runtime_kind=?))
		ORDER BY s.last_active_ms DESC,s.updated_at DESC,s.id`, string(surface.StatusBusy), string(surface.StatusOffline), sinceMS, string(surface.RuntimeAgentInbox))
	if err != nil {
		return nil, err
	}
	return appendRows(nil, rows, scanCatalogSession)
}

// CatalogSurfaces returns the last health each surface's discovery recorded.
func (r *Registry) CatalogSurfaces() ([]CatalogSurfaceState, error) {
	return catalogSurfaces(r.read)
}

func catalogSurfaces(q rowQuerier) ([]CatalogSurfaceState, error) {
	return queryRows(q, []CatalogSurfaceState{}, func(row rowScanner) (CatalogSurfaceState, error) {
		var state CatalogSurfaceState
		var observedAt string
		if err := row.Scan(&state.Surface, &state.Health, &state.Detail, &observedAt); err != nil {
			return state, err
		}
		parsed, err := parseTimestamp(observedAt)
		if err != nil {
			return state, fmt.Errorf("parse catalog surface observation: %w", err)
		}
		state.ObservedAt = parsed
		return state, nil
	}, `SELECT surface,health,detail,observed_at FROM catalog_surfaces ORDER BY surface`)
}

// deleteUnheldClaudeSessionTx removes a Claude row whose process moved to
// another conversation before writing one of its own: it has no transcript to
// read or resume, so nothing can reach it. A row a person named, a coordinator
// runs as, or a message still waits for stays offline.
func deleteUnheldClaudeSessionTx(tx *sql.Tx, sessionID string) error {
	res, err := tx.Exec(`DELETE FROM sessions WHERE id=?1 AND surface=?2 AND host_id='' AND transcript='' AND has_local=0
		AND NOT EXISTS (SELECT 1 FROM aliases WHERE session_id=?1)
		AND NOT EXISTS (SELECT 1 FROM coordinators WHERE session_id=?1)
		AND NOT EXISTS (SELECT 1 FROM tasks WHERE child_session_id=?1)
		AND NOT EXISTS (SELECT 1 FROM message_queue WHERE session_id=?1 AND status IN ('pending','inflight'))`, sessionID, string(surface.KindClaude))
	if err != nil {
		return err
	}
	if deleted, _ := res.RowsAffected(); deleted == 0 {
		return nil
	}
	return syncDeliveryAsksTx(tx, time.Now())
}

func (r *Registry) CatalogProjection(sessionID string) (string, bool, error) {
	var fingerprint string
	err := r.read.QueryRow(`SELECT projection_fingerprint FROM catalog_sessions WHERE session_id=?`, sessionID).Scan(&fingerprint)
	if err == sql.ErrNoRows {
		return "", false, nil
	}
	return fingerprint, err == nil, err
}
