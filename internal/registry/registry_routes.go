package registry

import (
	"errors"
	"fmt"
	"regexp"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
	_ "modernc.org/sqlite"
)

func (r *Registry) AddRoute(from, to, pattern string) (int64, error) {
	return r.AddRouteWithOptions(from, to, pattern, false)
}

func (r *Registry) AddRouteWithOptions(from, to, pattern string, once bool) (int64, error) {
	return r.AddRelayRoute(from, to, pattern, once, HandoffTurnFinished)
}

func (r *Registry) AddRelayRoute(from, to, pattern string, once bool, handoff string) (int64, error) {
	if handoff == "" {
		handoff = HandoffTurnFinished
	}
	if handoff != HandoffTurnFinished && handoff != HandoffGoalCompleted {
		return 0, fmt.Errorf("handoff must be turn_finished or goal_completed")
	}
	if _, err := regexp.Compile(pattern); err != nil {
		return 0, fmt.Errorf("invalid relay pattern: %w", err)
	}
	if from == to {
		return 0, fmt.Errorf("relay route cannot target its source")
	}
	tx, err := r.db.Begin()
	if err != nil {
		return 0, err
	}
	defer tx.Rollback()
	if err := relaysMovingTx(tx, from); err != nil {
		return 0, err
	}
	var cycle int
	err = tx.QueryRow(`
		WITH RECURSIVE reachable(id) AS (
			SELECT to_session FROM routes WHERE from_session=? AND active=1
			UNION
			SELECT routes.to_session FROM routes JOIN reachable ON routes.from_session=reachable.id WHERE routes.active=1
		)
		SELECT COUNT(*) FROM reachable WHERE id=?`, to, from).Scan(&cycle)
	if err != nil {
		return 0, err
	}
	if cycle > 0 {
		return 0, fmt.Errorf("relay route would create a cycle")
	}
	res, err := tx.Exec(`INSERT INTO routes (from_session,to_session,pattern,once_only,handoff,event_cursor) VALUES (?,?,?,?,?,COALESCE((SELECT MAX(id) FROM relay_events),0))`, from, to, pattern, b2i(once), handoff)
	if err != nil {
		return 0, err
	}
	id, err := res.LastInsertId()
	if err != nil {
		return 0, err
	}
	if err := tx.Commit(); err != nil {
		return 0, err
	}
	return id, nil
}

func (r *Registry) MoveRelayRoutes(from, to string) error {
	tx, err := r.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if err := relaysMovingTx(tx, from, to); err != nil {
		return err
	}
	for _, query := range routeMoves {
		if _, err := tx.Exec(query, from, to); err != nil {
			return err
		}
	}
	return tx.Commit()
}

type WatchedSession struct {
	ID      string
	Surface surface.SurfaceKind
	Armed   bool
	// OpenTurnOnly is a session watched only to see its newest turn end, so seeing it busy does not arm a push.
	OpenTurnOnly bool
	// NewestTurn is the session's NewestTurn as the list was read, before any observation made from it.
	NewestTurn int64
}

// TurnEndWatch is how long a turn opened with no completion seen keeps its session watched, unless its session exits first.
const TurnEndWatch = 24 * time.Hour

const watchedForWork = `
	SELECT from_session FROM routes WHERE active=1
	UNION SELECT to_session FROM routes WHERE active=1
	UNION SELECT session_id FROM message_queue WHERE status IN ('pending','inflight')
	UNION SELECT session_id FROM session_runtime WHERE held_completion_turn_id<>''
	UNION SELECT session_id FROM session_runtime WHERE notification_armed=1
	UNION SELECT child_session_id FROM tasks WHERE state='running'
	UNION SELECT session_id FROM asks WHERE origin='` + AskOriginQuestion + `' AND state='open'
	UNION SELECT target_session_id FROM delivery_intents WHERE ` + awaitingTurnRow + ` AND accepted_at_ms>=?`

const watchedForTurnEnd = `
	SELECT te.session_id FROM turn_ends te
	WHERE te.started_at_ms>=? AND te.completed_turn_id='' AND te.stopped_at_ms=0 AND NOT EXISTS (SELECT 1 FROM turn_ends later WHERE later.session_id=te.session_id AND later.started_at_ms>te.started_at_ms)`

const watchedSessionsQuery = `
	SELECT s.id,s.surface,EXISTS(SELECT 1 FROM session_runtime r WHERE r.session_id=s.id AND r.notification_armed=1),
		s.id NOT IN (` + watchedForWork + `),
		COALESCE((SELECT MAX(te.started_at_ms) FROM turn_ends te WHERE te.session_id=s.id),0)
	FROM sessions s
	WHERE s.host_id='' AND s.id IN (` + watchedForWork + ` UNION ` + watchedForTurnEnd + `)
	ORDER BY s.surface,s.id`

func (r *Registry) WatchedSessions() ([]WatchedSession, error) {
	now := time.Now()
	work := awaitingTurnArgs(now)
	args := append(append(append([]any{}, work...), work...), now.Add(-TurnEndWatch).UnixMilli())
	rows, err := r.read.Query(watchedSessionsQuery, args...)
	if err != nil {
		return nil, err
	}
	return appendRows(nil, rows, func(row rowScanner) (WatchedSession, error) {
		var session WatchedSession
		var kind string
		err := row.Scan(&session.ID, &kind, &session.Armed, &session.OpenTurnOnly, &session.NewestTurn)
		session.Surface = surface.SurfaceKind(kind)
		return session, err
	})
}

func (r *Registry) RemoveRoute(id int64) error {
	tx, err := r.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	var source string
	var active bool
	if err := tx.QueryRow(`SELECT from_session,active FROM routes WHERE id=?`, id).Scan(&source, &active); err != nil {
		return fmt.Errorf("relay route %d does not exist: %w", id, err)
	}
	if active {
		if err := relaysMovingTx(tx, source); err != nil {
			return err
		}
	}
	if _, err := tx.Exec(`DELETE FROM routes WHERE id=?`, id); err != nil {
		return err
	}
	key, err := relaySourceKeyOf(tx, source)
	if err != nil && !errors.Is(err, errNoRelayTranscript) {
		return err
	}
	if err == nil {
		if err := dropOrphanRelaySourceTx(tx, key); err != nil {
			return err
		}
	}
	return tx.Commit()
}

type RouteRow struct {
	Handoff      string `json:"handoff"`
	EventCursor  int64  `json:"eventCursor"`
	PendingCount int64  `json:"pendingCount"`
	LastGoalKey  string `json:"-"`
	LastError    string `json:"lastError,omitempty"`
	Failed       bool   `json:"-"`
	State        string `json:"state"`
	ID           int64  `json:"id"`
	FromSession  string `json:"fromSession"`
	ToSession    string `json:"toSession"`
	Pattern      string `json:"pattern"`
	Once         bool   `json:"once"`
	Active       bool   `json:"active"`
	Paused       bool   `json:"paused"`
	PausedAt     string `json:"pausedAt,omitempty"`
	FireCount    int64  `json:"fireCount"`
	LastFiredAt  string `json:"lastFiredAt,omitempty"`
}

const (
	RelayActive   = "active"
	RelayPaused   = "paused"
	RelayFailed   = "failed"
	RelayComplete = "complete"
)

func relayState(route RouteRow) string {
	switch {
	case !route.Active:
		return RelayComplete
	case route.Paused:
		return RelayPaused
	case route.Failed:
		return RelayFailed
	}
	return RelayActive
}

func (r *Registry) ListRoutes() ([]RouteRow, error) {
	rows, err := r.read.Query(`SELECT r.id, r.from_session, r.to_session, r.pattern, r.once_only, r.active,
		COUNT(d.completion_id), COALESCE(MAX(d.delivered_at), ''), r.handoff, r.event_cursor, r.last_goal_key, r.last_error, r.failed, r.paused_at_ms, (SELECT COUNT(*) FROM relay_events e JOIN sessions s ON s.id=r.from_session WHERE e.source_key=` + relaySourceKey + ` AND e.id>r.event_cursor)
		FROM routes r LEFT JOIN relay_deliveries d ON d.route_id = r.id
		GROUP BY r.id, r.from_session, r.to_session, r.pattern, r.once_only, r.active
		ORDER BY r.id`)
	if err != nil {
		return nil, err
	}
	return appendRows(nil, rows, func(row rowScanner) (RouteRow, error) {
		var route RouteRow
		var once, active, failed int
		var pausedAt int64
		err := row.Scan(&route.ID, &route.FromSession, &route.ToSession, &route.Pattern, &once, &active, &route.FireCount, &route.LastFiredAt, &route.Handoff, &route.EventCursor, &route.LastGoalKey, &route.LastError, &failed, &pausedAt, &route.PendingCount)
		route.Once = once != 0
		route.Active = active != 0
		route.Failed = failed != 0
		if pausedAt != 0 {
			route.Paused = true
			route.PausedAt = time.UnixMilli(pausedAt).UTC().Format(time.RFC3339)
		}
		route.State = relayState(route)
		return route, err
	})
}

func (r *Registry) DeactivateRoute(id int64) error {
	res, err := r.db.Exec(`UPDATE routes SET active=0 WHERE id=? AND active=1`, id)
	if err != nil {
		return err
	}
	if n, _ := res.RowsAffected(); n != 1 {
		return fmt.Errorf("active relay route %d does not exist", id)
	}
	return nil
}
