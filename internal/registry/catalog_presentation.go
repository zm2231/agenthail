package registry

import (
	"context"
	"database/sql"
	"encoding/json"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
)

type CatalogPresentationSubagent struct {
	ParentID, RootID string
	Depth            int
	Nickname, Role   string
}

type CatalogPresentationFreshness struct {
	Generation uint64
	Stale      bool
}

type CatalogPresentationRow struct {
	ID, HostID                             string
	Name, Surface, Status, Cwd             string
	Ended                                  bool
	RuntimeKind, Source, Transport         string
	UnavailableReason                      string
	LastActive, RegisteredAt               time.Time
	Subagent                               *CatalogPresentationSubagent
	StartedBy                              string
	Task                                   bool
	WaitingOn, BackgroundTasks, UsageLimit json.RawMessage
	TurnStop                               json.RawMessage
	Alias                                  sql.NullString
	QueueCount                             int
	Archived                               bool
	Freshness                              CatalogPresentationFreshness
	Retired                                bool
	PinnedAt                               time.Time
	ReadState                              *surface.ReadState
	Snooze                                 Snooze
	TurnEnd                                *TurnEnd
	Judgment                               *TurnJudgment
	Ask                                    *Ask
	Work                                   *WorkRecord
	Launches                               []Launch
	PRs                                    []SessionPR
	Move                                   *MoveShown
}

type CatalogPresentation struct {
	HostEpoch    string
	CatalogSeq   uint64
	Rows         []CatalogPresentationRow
	Limits       map[string]LimitResume
	Fingerprints map[string]json.RawMessage
	History      bool
	Retired      []CatalogRetiredCount
}

func (r *Registry) ReadCatalogPresentation(ctx context.Context, stale func(id string, generation uint64) bool) (CatalogPresentation, error) {
	return r.readCatalogPresentation(ctx, true, stale)
}

func (r *Registry) ReadCurrentCatalogPresentation(ctx context.Context, stale func(id string, generation uint64) bool) (CatalogPresentation, error) {
	return r.readCatalogPresentation(ctx, false, stale)
}

func (r *Registry) readCatalogPresentation(ctx context.Context, history bool, stale func(id string, generation uint64) bool) (CatalogPresentation, error) {
	tx, err := r.read.BeginTx(ctx, nil)
	if err != nil {
		return CatalogPresentation{}, err
	}
	defer tx.Rollback()
	epoch, err := catalogHostEpochTx(tx, false)
	if err != nil {
		return CatalogPresentation{}, err
	}
	var seq sql.NullInt64
	if err := tx.QueryRowContext(ctx, `SELECT MAX(seq) FROM catalog_events`).Scan(&seq); err != nil {
		return CatalogPresentation{}, err
	}
	read := CatalogPresentation{HostEpoch: epoch, CatalogSeq: uint64(seq.Int64), Rows: []CatalogPresentationRow{}, Fingerprints: map[string]json.RawMessage{}}
	if read.Rows, err = catalogPresentationRows(ctx, tx, history); err != nil {
		return CatalogPresentation{}, err
	}
	listed := ""
	if !history {
		if listed, err = presentationRowIDs(read.Rows); err != nil {
			return CatalogPresentation{}, err
		}
	}
	ends, err := currentTurnEndsOf(ctx, tx, listed)
	if err != nil {
		return CatalogPresentation{}, err
	}
	judgments, err := currentTurnJudgmentsOf(ctx, tx, listed)
	if err != nil {
		return CatalogPresentation{}, err
	}
	asks, err := rowAsks(ctx, tx)
	if err != nil {
		return CatalogPresentation{}, err
	}
	works, err := presentationWork(ctx, tx)
	if err != nil {
		return CatalogPresentation{}, err
	}
	prs, err := presentationPRs(ctx, tx)
	if err != nil {
		return CatalogPresentation{}, err
	}
	launches, err := presentationLaunches(ctx, tx)
	if err != nil {
		return CatalogPresentation{}, err
	}
	moves, err := unfinishedMovesOut(tx, "")
	if err != nil {
		return CatalogPresentation{}, err
	}
	for i := range read.Rows {
		if move, ok := moves[read.Rows[i].ID]; ok {
			read.Rows[i].Move = &move
		}
		if end, ok := ends[read.Rows[i].ID]; ok {
			read.Rows[i].TurnEnd = &end
		}
		if judgment, ok := judgments[read.Rows[i].ID]; ok {
			read.Rows[i].Judgment = &judgment
		}
		if ask, ok := asks[read.Rows[i].ID]; ok {
			read.Rows[i].Ask = &ask
		}
		if work, ok := works[read.Rows[i].ID]; ok {
			read.Rows[i].Work = &work
		}
		read.Rows[i].PRs = prs[read.Rows[i].ID]
		read.Rows[i].Launches = launches[read.Rows[i].ID]
	}
	read.History = history
	if !history {
		if read.Retired, err = r.catalogRetiredCounts(ctx, tx); err != nil {
			return CatalogPresentation{}, err
		}
	}
	if read.Limits, err = catalogPresentationLimits(ctx, tx); err != nil {
		return CatalogPresentation{}, err
	}
	var needed []string
	for _, row := range read.Rows {
		if stale(row.ID, row.Freshness.Generation) {
			needed = append(needed, row.ID)
		}
	}
	if read.Fingerprints, err = catalogFingerprints(ctx, tx, needed); err != nil {
		return CatalogPresentation{}, err
	}
	return read, tx.Commit()
}

func presentationRowIDs(rows []CatalogPresentationRow) (string, error) {
	ids := make([]string, len(rows))
	for i, row := range rows {
		ids[i] = row.ID
	}
	encoded, err := json.Marshal(ids)
	return string(encoded), err
}

func catalogPresentationRows(ctx context.Context, tx *sql.Tx, history bool) ([]CatalogPresentationRow, error) {
	from := `FROM catalog_sessions cs`
	if !history {
		from = `FROM (` + catalogUnretiredSessions + `) unretired CROSS JOIN catalog_sessions cs ON cs.session_id=unretired.session_id`
	}
	rows, err := tx.QueryContext(ctx, catalogPresentationSelect+from+catalogPresentationJoins)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	result := []CatalogPresentationRow{}
	for rows.Next() {
		var row CatalogPresentationRow
		var lastActive int64
		var registered string
		var subagent CatalogPresentationSubagent
		var waiting, background, limit, stop string
		var pinnedAt, snoozedAt, snoozedUntil int64
		var snoozeWake, starterHost string
		var firstUnread, revision string
		if err := rows.Scan(&row.ID, &row.HostID, &row.Name, &row.Surface, &row.Status, &row.Ended, &row.Cwd, &lastActive, &row.RuntimeKind, &row.Source, &row.Transport,
			&row.UnavailableReason, &subagent.ParentID, &subagent.RootID, &subagent.Depth, &subagent.Nickname, &subagent.Role, &waiting, &background, &limit, &stop,
			&row.Alias, &row.QueueCount, &row.Archived, &row.Freshness.Generation, &row.Freshness.Stale, &row.Retired, &registered,
			&pinnedAt, &snoozedAt, &snoozedUntil, &snoozeWake, &row.StartedBy, &starterHost, &row.Task, &firstUnread, &revision); err != nil {
			return nil, err
		}
		row.StartedBy = QualifiedStarter(starterHost, row.StartedBy)
		row.PinnedAt = unixMilliOrZero(pinnedAt)
		if revision != "" {
			row.ReadState = &surface.ReadState{FirstUnread: firstUnread, Revision: revision}
		}
		row.Snooze = scanSnooze(snoozedAt, snoozedUntil, snoozeWake)
		if row.RegisteredAt, err = parseRegisteredAt(registered); err != nil {
			return nil, err
		}
		if lastActive > 0 {
			row.LastActive = time.UnixMilli(lastActive).UTC()
		}
		if subagent.ParentID != "" {
			row.Subagent = &subagent
		}
		row.WaitingOn, row.BackgroundTasks, row.UsageLimit, row.TurnStop = presentationJSON(waiting), presentationJSON(background), presentationJSON(limit), presentationJSON(stop)
		result = append(result, row)
	}
	return result, rows.Err()
}

func presentationJSON(raw string) json.RawMessage {
	if raw == "" || raw == "null" {
		return nil
	}
	return json.RawMessage(raw)
}

func catalogPresentationLimits(ctx context.Context, tx *sql.Tx) (map[string]LimitResume, error) {
	rows, err := tx.QueryContext(ctx, `SELECT `+limitResumeColumns+` FROM limit_resumes WHERE state!='released'`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	limits := map[string]LimitResume{}
	for rows.Next() {
		limit, err := scanLimitResume(rows)
		if err != nil {
			return nil, err
		}
		limits[limit.SessionID] = limit
	}
	return limits, rows.Err()
}

func catalogFingerprints(ctx context.Context, tx *sql.Tx, ids []string) (map[string]json.RawMessage, error) {
	result := make(map[string]json.RawMessage, len(ids))
	if len(ids) == 0 {
		return result, nil
	}
	encoded, err := json.Marshal(ids)
	if err != nil {
		return nil, err
	}
	rows, err := tx.QueryContext(ctx, `SELECT session_id,projection_fingerprint FROM catalog_sessions WHERE session_id IN (SELECT value FROM json_each(?))`, string(encoded))
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	for rows.Next() {
		var id, data string
		if err := rows.Scan(&id, &data); err != nil {
			return nil, err
		}
		if data == "" {
			data = "{}"
		}
		result[id] = json.RawMessage(data)
	}
	return result, rows.Err()
}

const catalogPresentationSelect = `SELECT s.id,s.host_id,s.name,s.surface,s.status,s.ended,s.cwd,s.last_active_ms,s.runtime_kind,s.source,s.transport,
 CASE WHEN s.host_id!='' THEN cs.unavailable_reason ELSE '' END,s.parent_session_id,s.root_session_id,s.subagent_depth,s.agent_nickname,s.agent_role,
 CAST(cs.waiting_on AS TEXT),CAST(cs.background_tasks AS TEXT),CAST(cs.usage_limit AS TEXT),CAST(cs.turn_stop AS TEXT),
 a.name,cs.host_queue_count+COALESCE(q.n,0),
 sa.session_id IS NOT NULL OR COALESCE(p.archived_at_ms,0)>0,
 cs.projection_generation,(cs.misses>0 OR cs.discovery_failures>0 OR (s.host_id!='' AND cs.unavailable_reason!='')),
 cs.retired,s.registered_at,s.pinned_at_ms,
 s.snoozed_at_ms,s.snoozed_until_ms,s.snooze_wake,COALESCE(o.creator_session_id,''),COALESCE(sc.host_id,''),
 EXISTS (SELECT 1 FROM tasks t WHERE t.child_session_id=s.id),
 COALESCE(rs.first_unread,''),COALESCE(rs.revision,'')
 `

const catalogPresentationJoins = ` JOIN sessions s ON s.id=cs.session_id
 LEFT JOIN aliases a ON a.session_id=s.id
 LEFT JOIN session_origins o ON o.session_id=s.id AND o.via='agent'
 LEFT JOIN sessions sc ON sc.id=o.creator_session_id
 LEFT JOIN (SELECT session_id,COUNT(*) n FROM message_queue WHERE status IN ('pending','inflight') GROUP BY session_id) q ON q.session_id=s.id
 LEFT JOIN session_archive sa ON sa.session_id=s.id
 LEFT JOIN codex_read_states rs ON rs.session_id=s.id
 LEFT JOIN projects p ON p.id=json_extract(cs.host_project,'$.localId')
 ORDER BY cs.session_id`
