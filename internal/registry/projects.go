package registry

import (
	"database/sql"
	"errors"
	"fmt"
	"slices"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
)

// ProjectRecord is a folder added as a project on this host, or the archive
// state of a repository's implicit project (Added false).
type ProjectRecord struct {
	ID            string
	WorkspaceRoot string
	Title         string
	Added         bool
	Key           string
	Repository    []byte
	// Worktree marks an added linked worktree root: a project of its own on
	// this host, whose folders are never read as the main checkout's.
	Worktree bool
	// Joined marks a key given by joining the folder to a project, which
	// the folder's repository never replaces.
	Joined     bool
	CreatedAt  time.Time
	ArchivedAt time.Time
}

// Queued holds the archived sessions with work waiting in their queue, read
// with the archive itself: an archive cancels what waits, so what is left
// came after it. ByProject names the project whose archive archived a session.
type ArchiveState struct {
	Sessions map[string]time.Time
	Projects map[string]time.Time
	Queued   map[string]bool
	// Delivered is when the last send that reached an archived session began,
	// for sends begun after its archive by anyone but Agenthail itself. A send
	// counts from when it began, so one begun before an archive never undoes it.
	Delivered map[string]time.Time
	ByProject map[string]string
}

// WorkspaceTakenError refuses a second project for a folder.
type WorkspaceTakenError struct {
	WorkspaceRoot string
	ProjectID     string
}

func (e *WorkspaceTakenError) Error() string {
	return fmt.Sprintf("Workspace %s already belongs to project %s.", e.WorkspaceRoot, e.ProjectID)
}

// AddProject records an added project; the archive state and lead of the
// implicit project it supersedes pass to it.
func (r *Registry) AddProject(project ProjectRecord, supersedes string) (ProjectMoveOutcome, error) {
	if project.ID == "" || project.WorkspaceRoot == "" || project.Title == "" {
		return ProjectMoveOutcome{}, fmt.Errorf("project id, workspace root and title are required")
	}
	tx, err := r.db.Begin()
	if err != nil {
		return ProjectMoveOutcome{}, err
	}
	defer tx.Rollback()
	var existingID string
	var added int
	var archivedAt int64
	err = tx.QueryRow(`SELECT id,added,archived_at_ms FROM projects WHERE workspace_root=?`, project.WorkspaceRoot).Scan(&existingID, &added, &archivedAt)
	switch {
	case err == nil && added == 1:
		return ProjectMoveOutcome{}, &WorkspaceTakenError{WorkspaceRoot: project.WorkspaceRoot, ProjectID: existingID}
	case err == nil:
		if _, err := tx.Exec(`DELETE FROM projects WHERE id=?`, existingID); err != nil {
			return ProjectMoveOutcome{}, err
		}
	case !errors.Is(err, sql.ErrNoRows):
		return ProjectMoveOutcome{}, err
	}
	if _, err := tx.Exec(`INSERT INTO projects(id,workspace_root,title,added,project_key,repository,created_at_ms,archived_at_ms,worktree,joined) VALUES(?,?,?,1,?,?,?,?,?,?)`,
		project.ID, project.WorkspaceRoot, project.Title, project.Key, append([]byte{}, project.Repository...), project.CreatedAt.UnixMilli(), archivedAt, project.Worktree, project.Joined); err != nil {
		return ProjectMoveOutcome{}, err
	}
	if _, err := tx.Exec(`DELETE FROM removed_project_ledgers WHERE workspace_root=? AND project_id=?`, project.WorkspaceRoot, project.ID); err != nil {
		return ProjectMoveOutcome{}, err
	}
	outcome, err := r.handOverProjectTx(tx, supersedes, project.effectiveID())
	if err != nil {
		return outcome, err
	}
	return outcome, tx.Commit()
}

// RemoveProject deletes an added project, keeping a ledger it holds for its
// folder; its lead passes to the fallback project the folder returns to.
func (r *Registry) RemoveProject(id, fallback string) (ProjectMoveOutcome, error) {
	tx, err := r.db.Begin()
	if err != nil {
		return ProjectMoveOutcome{}, err
	}
	defer tx.Rollback()
	var key string
	if err := tx.QueryRow(`SELECT project_key FROM projects WHERE id=? AND added=1`, id).Scan(&key); err != nil {
		return ProjectMoveOutcome{}, err
	}
	if err := keepRemovedProjectLedger(tx, id, time.Now()); err != nil {
		return ProjectMoveOutcome{}, err
	}
	if _, err := tx.Exec(`DELETE FROM projects WHERE id=? AND added=1`, id); err != nil {
		return ProjectMoveOutcome{}, err
	}
	outcome, err := r.handOverProjectTx(tx, ProjectRecord{ID: id, Key: key}.effectiveID(), fallback)
	if err != nil {
		return outcome, err
	}
	return outcome, tx.Commit()
}

func (p ProjectRecord) effectiveID() string {
	if p.Key != "" {
		return p.Key
	}
	return p.ID
}

type ProjectHandOverError struct{ Refusal ProjectMoveRefusal }

func (e ProjectHandOverError) Error() string {
	return fmt.Sprintf("the lead and settings of %s cannot move to %s: %s", e.Refusal.From, e.Refusal.To, e.Refusal.Reason)
}

func (r *Registry) handOverProjectTx(tx *sql.Tx, from, to string) (ProjectMoveOutcome, error) {
	if from == "" || to == "" || from == to {
		return ProjectMoveOutcome{}, nil
	}
	identity, err := hostIdentityTx(tx)
	if err != nil {
		return ProjectMoveOutcome{}, err
	}
	outcome, err := applyProjectMoveTx(tx, ProjectMove{From: from, To: to, ChangedAt: r.now().Truncate(time.Millisecond), OriginHost: identity})
	if err == nil && outcome.Refused != nil {
		err = ProjectHandOverError{Refusal: *outcome.Refused}
	}
	return outcome, err
}

// SetProjectTitle names an added project; an id of no added project is
// sql.ErrNoRows.
func (r *Registry) SetProjectTitle(id, title string) error {
	result, err := r.db.Exec(`UPDATE projects SET title=? WHERE id=? AND added=1`, title, id)
	if err != nil {
		return err
	}
	if changed, err := result.RowsAffected(); err != nil {
		return err
	} else if changed == 0 {
		return sql.ErrNoRows
	}
	return nil
}

// SetProjectRepository keys an added project by its folder's repository.
// The first key carries what the project kept under its own id to the key:
// its lead and their history, settings, links and tile. When the key already
// has a lead of its own on this host the project keeps its own id, and the
// outcome names why; its ledger stays under its own id either way. A later
// key follows the project's move from its earlier one. It answers
// sql.ErrNoRows when id is no longer an added project whose key follows its
// repository: removed, or joined to a project.
func (r *Registry) SetProjectRepository(id, key string, repository []byte) (ProjectMoveOutcome, error) {
	if key == "" {
		return ProjectMoveOutcome{}, fmt.Errorf("a project's repository key is required")
	}
	tx, err := r.db.Begin()
	if err != nil {
		return ProjectMoveOutcome{}, err
	}
	defer tx.Rollback()
	var current string
	if err := tx.QueryRow(`SELECT project_key FROM projects WHERE id=? AND added=1 AND joined=0`, id).Scan(&current); err != nil {
		return ProjectMoveOutcome{}, err
	}
	var outcome ProjectMoveOutcome
	if current == "" {
		identity, err := hostIdentityTx(tx)
		if err != nil {
			return outcome, err
		}
		if outcome, err = keyProjectTx(tx, ProjectMove{From: id, To: key, ChangedAt: r.now().Truncate(time.Millisecond), OriginHost: identity}); err != nil || outcome.Refused != nil {
			if err == nil && outcome.NewRefusal {
				err = tx.Commit()
			}
			return outcome, err
		}
	}
	if _, err := tx.Exec(`UPDATE projects SET project_key=?,repository=? WHERE id=?`, key, append([]byte{}, repository...), id); err != nil {
		return outcome, err
	}
	return outcome, tx.Commit()
}

func keyProjectTx(tx *sql.Tx, move ProjectMove) (ProjectMoveOutcome, error) {
	held, err := projectHoldings(tx, move.From)
	if err != nil {
		return ProjectMoveOutcome{Move: move}, err
	}
	target, err := projectHoldings(tx, move.To)
	if err != nil {
		return ProjectMoveOutcome{Move: move}, err
	}
	if held.lead && target.lead {
		var same int
		if err := tx.QueryRow(`SELECT COUNT(*) FROM project_move_refusals WHERE from_key=? AND to_key=?`, move.From, move.To).Scan(&same); err != nil || same > 0 {
			return ProjectMoveOutcome{Move: move, Refused: &ProjectMoveRefusal{From: move.From, To: move.To}}, err
		}
		return refuseProjectMoveTx(tx, move, fmt.Sprintf("%s already has its own lead on this computer; clear one of the two leads to join them", strings.TrimPrefix(move.To, "repo:")))
	}
	if err := clearProjectMoveRefusalTx(tx, move.From); err != nil {
		return ProjectMoveOutcome{Move: move}, err
	}
	return ProjectMoveOutcome{Move: move, Moved: held.any()}, carryProjectTx(tx, move, held)
}

func carryProjectTx(tx *sql.Tx, move ProjectMove, held projectHolding) error {
	if err := moveProjectRowsTx(tx, move, held); err != nil {
		return err
	}
	if err := moveProjectLinksTx(tx, move); err != nil {
		return err
	}
	if err := moveProjectSettingsTx(tx, move); err != nil {
		return err
	}
	if err := moveProjectTilesTx(tx, move); err != nil {
		return err
	}
	if held.lead {
		if _, err := publishCoordinatorTx(tx, move.To); err != nil {
			return err
		}
	}
	return nil
}

func (r *Registry) ListProjects() ([]ProjectRecord, error) {
	rows, err := r.read.Query(`SELECT id,workspace_root,title,added,project_key,repository,created_at_ms,archived_at_ms,worktree,joined FROM projects ORDER BY title,workspace_root`)
	if err != nil {
		return nil, err
	}
	return appendRows([]ProjectRecord{}, rows, func(row rowScanner) (ProjectRecord, error) {
		var project ProjectRecord
		var added, worktree, joined int
		var createdAt, archivedAt int64
		err := row.Scan(&project.ID, &project.WorkspaceRoot, &project.Title, &added, &project.Key, &project.Repository, &createdAt, &archivedAt, &worktree, &joined)
		project.Added = added == 1
		project.Worktree = worktree == 1
		project.Joined = joined == 1
		project.CreatedAt = time.UnixMilli(createdAt).UTC()
		if archivedAt > 0 {
			project.ArchivedAt = time.UnixMilli(archivedAt).UTC()
		}
		return project, err
	})
}

// ArchiveProject archives an added project, or writes the archive row of an
// implicit one.
func (r *Registry) ArchiveProject(project ProjectRecord, at time.Time) error {
	if project.ID == "" || project.WorkspaceRoot == "" {
		return fmt.Errorf("project id and workspace root are required")
	}
	_, err := r.db.Exec(`INSERT INTO projects(id,workspace_root,title,added,archived_at_ms) VALUES(?,?,?,0,?)
		ON CONFLICT(id) DO UPDATE SET archived_at_ms=excluded.archived_at_ms`, project.ID, project.WorkspaceRoot, project.Title, at.UnixMilli())
	return err
}

// UnarchiveProject returns the sessions whose run the project's archive
// stopped.
func (r *Registry) UnarchiveProject(id string) ([]string, error) {
	tx, err := r.db.Begin()
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()
	stopped, err := unarchiveProjectTx(tx, id)
	if err != nil {
		return nil, err
	}
	if err := tx.Commit(); err != nil {
		return nil, err
	}
	r.signalChange(ChangeSessions)
	return stopped, nil
}

// An implicit project's row exists only to hold its archive state, so
// unarchiving removes it; an added project's row stays. The sessions the
// project's archive archived are unarchived with it, and those whose run the
// archive stopped are returned.
func unarchiveProjectTx(tx *sql.Tx, id string) ([]string, error) {
	if _, err := tx.Exec(`UPDATE projects SET archived_at_ms=0 WHERE id=?`, id); err != nil {
		return nil, err
	}
	rows, err := tx.Query(`DELETE FROM session_archive WHERE project_id=? RETURNING session_id,stopped_run`, id)
	if err != nil {
		return nil, err
	}
	var stopped []string
	for rows.Next() {
		var sessionID string
		var run bool
		if err := rows.Scan(&sessionID, &run); err != nil {
			rows.Close()
			return nil, err
		}
		if run {
			stopped = append(stopped, sessionID)
		}
	}
	if err := rows.Close(); err != nil {
		return nil, err
	}
	slices.Sort(stopped)
	_, err = tx.Exec(`DELETE FROM projects WHERE id=? AND added=0`, id)
	return stopped, err
}

func (r *Registry) ArchiveSession(sessionID string, at time.Time) error {
	return r.archiveSession(sessionID, "", false, at)
}

// ArchiveStoppedSession records whether the archive stopped the session's run,
// and the project whose archive made it, if any.
func (r *Registry) ArchiveStoppedSession(sessionID, projectID string, stoppedRun bool, at time.Time) error {
	return r.archiveSession(sessionID, projectID, stoppedRun, at)
}

func (r *Registry) archiveSession(sessionID, projectID string, stoppedRun bool, at time.Time) error {
	tx, err := r.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	result, err := tx.Exec(`INSERT INTO session_archive(session_id,archived_at_ms,project_id,stopped_run) SELECT id,?,?,? FROM sessions WHERE id=?
		ON CONFLICT(session_id) DO UPDATE SET archived_at_ms=excluded.archived_at_ms,project_id=excluded.project_id,stopped_run=MAX(stopped_run,excluded.stopped_run)`, at.UnixMilli(), projectID, stoppedRun, sessionID)
	if err != nil {
		return err
	}
	if changed, err := result.RowsAffected(); err != nil {
		return err
	} else if changed == 0 {
		return sql.ErrNoRows
	}
	if err := cancelTaskTx(tx, sessionID, "", at); err != nil {
		return err
	}
	if _, err := tx.Exec(`UPDATE session_credentials SET revoked_at_ms=?,revoked_reason=? WHERE session_id=? AND revoked_at_ms=0`, at.UnixMilli(), RevokedSessionArchive, sessionID); err != nil {
		return err
	}
	canceled, err := cancelPendingForArchiveTx(tx, sessionID, at)
	if err != nil {
		return err
	}
	if err := tx.Commit(); err != nil {
		return err
	}
	if len(canceled) > 0 {
		r.signalChange(ChangeMessages)
	}
	for _, entry := range canceled {
		_ = r.RecordHistory(entry)
	}
	return nil
}

const ArchivedUndelivered = "Not delivered: the session was archived before this message reached it"

// cancelPendingForArchiveTx cancels every message, compact and goal still
// waiting for an archived session, since delivering any of them would start
// it again. A message's sender sees it as not delivered. The archive holds
// the session's send gate, so a claimed item here was never sent.
func cancelPendingForArchiveTx(tx *sql.Tx, sessionID string, at time.Time) ([]HistoryEntry, error) {
	rows, err := tx.Query(`SELECT id,message,source_session_id FROM message_queue WHERE session_id=? AND status IN ('pending','inflight') AND host_request='' ORDER BY id`, sessionID)
	if err != nil {
		return nil, err
	}
	canceled, err := appendRows(nil, rows, func(row rowScanner) (HistoryEntry, error) {
		entry := HistoryEntry{Kind: "canceled", SessionID: sessionID, Result: "the session was archived"}
		err := row.Scan(&entry.QueueID, &entry.Message, &entry.SourceSessionID)
		return entry, err
	})
	if err != nil || len(canceled) == 0 {
		return nil, err
	}
	if _, err := tx.Exec(`UPDATE message_queue SET refused=0,status='canceled',inflight_at_ms=0,updated_at=datetime('now') WHERE session_id=? AND status IN ('pending','inflight') AND host_request=''`, sessionID); err != nil {
		return nil, err
	}
	for _, entry := range canceled {
		if err := finishQueuedDeliveryIntent(tx, entry.QueueID, ArchivedUndelivered); err != nil {
			return nil, err
		}
	}
	return canceled, syncDeliveryAsksTx(tx, at)
}

// UnarchiveSession reports whether the archive stopped the session's run.
func (r *Registry) UnarchiveSession(sessionID string) (bool, error) {
	var stoppedRun bool
	err := r.db.QueryRow(`DELETE FROM session_archive WHERE session_id=? RETURNING stopped_run`, sessionID).Scan(&stoppedRun)
	if errors.Is(err, sql.ErrNoRows) {
		return false, nil
	}
	if err == nil {
		r.signalChange(ChangeSessions)
	}
	return stoppedRun, err
}

func (r *Registry) ClearArchiveForActivity(sessionID, projectID string) error {
	tx, err := r.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if _, err := tx.Exec(`DELETE FROM session_archive WHERE session_id=?`, sessionID); err != nil {
		return err
	}
	if projectID != "" {
		if _, err := unarchiveProjectTx(tx, projectID); err != nil {
			return err
		}
	}
	if err := tx.Commit(); err != nil {
		return err
	}
	r.signalChange(ChangeSessions)
	return nil
}

func (r *Registry) ArchiveState() (ArchiveState, error) {
	state := ArchiveState{Sessions: map[string]time.Time{}, Projects: map[string]time.Time{}, Queued: map[string]bool{}, Delivered: map[string]time.Time{}, ByProject: map[string]string{}}
	rows, err := r.read.Query(`SELECT a.session_id,a.archived_at_ms,EXISTS(SELECT 1 FROM message_queue q WHERE q.session_id=a.session_id AND q.status IN ('pending','inflight')),
		COALESCE((SELECT CAST(ROUND((julianday(MAX(di.created_at))-2440587.5)*86400000.0) AS INTEGER) FROM delivery_intents di
			WHERE di.target_session_id=a.session_id AND di.sender_session_id<>?1 AND di.status IN (?2,?3) AND di.created_at>strftime('%Y-%m-%d %H:%M:%f',a.archived_at_ms/1000.0,'unixepoch')),0),
		a.project_id FROM session_archive a`,
		surface.SystemSessionID, DeliveryIntentSent, DeliveryIntentDelivered)
	if err != nil {
		return state, err
	}
	for rows.Next() {
		var id, projectID string
		var at, deliveredAt int64
		var queued bool
		if err := rows.Scan(&id, &at, &queued, &deliveredAt, &projectID); err != nil {
			rows.Close()
			return state, err
		}
		state.Sessions[id] = time.UnixMilli(at).UTC()
		if queued {
			state.Queued[id] = true
		}
		if deliveredAt > 0 {
			state.Delivered[id] = time.UnixMilli(deliveredAt).UTC()
		}
		if projectID != "" {
			state.ByProject[id] = projectID
		}
	}
	if err := rows.Close(); err != nil {
		return state, err
	}
	rows, err = r.read.Query(`SELECT id,archived_at_ms FROM projects WHERE archived_at_ms>0`)
	if err != nil {
		return state, err
	}
	defer rows.Close()
	for rows.Next() {
		var id string
		var at int64
		if err := rows.Scan(&id, &at); err != nil {
			return state, err
		}
		state.Projects[id] = time.UnixMilli(at).UTC()
	}
	return state, rows.Err()
}

func (r *Registry) StillClaimed(queueID int64) (bool, error) {
	return r.readExists(`SELECT EXISTS(SELECT 1 FROM message_queue WHERE id=? AND status='inflight')`, queueID)
}

type ProjectSession struct {
	ID         string
	Archived   bool
	Projection []byte
}

func (r *Registry) ProjectSessions(localID string) ([]ProjectSession, error) {
	rows, err := r.read.Query(`SELECT s.id,EXISTS(SELECT 1 FROM session_archive a WHERE a.session_id=s.id),cs.projection_fingerprint
		FROM catalog_sessions cs JOIN sessions s ON s.id=cs.session_id
		WHERE s.host_id='' AND cs.retired=0 AND json_valid(cs.host_project) AND json_extract(cs.host_project,'$.localId')=? ORDER BY s.rowid`, localID)
	if err != nil {
		return nil, err
	}
	return appendRows(nil, rows, func(row rowScanner) (ProjectSession, error) {
		var session ProjectSession
		var projection string
		err := row.Scan(&session.ID, &session.Archived, &projection)
		session.Projection = []byte(projection)
		return session, err
	})
}
