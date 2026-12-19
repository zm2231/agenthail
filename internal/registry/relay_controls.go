package registry

import (
	"database/sql"
	"errors"
	"fmt"
	"regexp"
)

type RelayEdit struct {
	ToSession *string
	Pattern   *string
	Once      *bool
	Handoff   *string
}

func (e RelayEdit) Empty() bool {
	return e.ToSession == nil && e.Pattern == nil && e.Once == nil && e.Handoff == nil
}

func (r *Registry) RelayRoute(id int64) (RouteRow, error) {
	routes, err := r.ListRoutes()
	if err != nil {
		return RouteRow{}, err
	}
	for _, route := range routes {
		if route.ID == id {
			return route, nil
		}
	}
	return RouteRow{}, fmt.Errorf("relay #%d does not exist", id)
}

func openRelayTx(tx *sql.Tx, id int64) (from string, paused bool, err error) {
	var active bool
	var pausedAt int64
	err = tx.QueryRow(`SELECT from_session,active,paused_at_ms FROM routes WHERE id=?`, id).Scan(&from, &active, &pausedAt)
	if errors.Is(err, sql.ErrNoRows) {
		return "", false, fmt.Errorf("relay #%d does not exist", id)
	}
	if err != nil {
		return "", false, err
	}
	if !active {
		return "", false, fmt.Errorf("relay #%d is complete; add a new relay instead", id)
	}
	return from, pausedAt != 0, relaysMovingTx(tx, from)
}

func (r *Registry) PauseRelayRoute(id int64) error {
	tx, err := r.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if _, paused, err := openRelayTx(tx, id); err != nil || paused {
		return err
	}
	if _, err := tx.Exec(`UPDATE routes SET paused_at_ms=? WHERE id=?`, r.now().UnixMilli(), id); err != nil {
		return err
	}
	return tx.Commit()
}

// ResumeRelayRoute starts after the source's newest captured reply, so replies
// from while the relay was paused are never sent; it returns how many it
// skipped. A non-empty goalKey marks a goal that ended during the pause, so it
// is not relayed later either.
func (r *Registry) ResumeRelayRoute(id int64, goalKey string) (int64, error) {
	tx, err := r.db.Begin()
	if err != nil {
		return 0, err
	}
	defer tx.Rollback()
	from, paused, err := openRelayTx(tx, id)
	if err != nil || !paused {
		return 0, err
	}
	var skipped int64
	var latest sql.NullInt64
	err = tx.QueryRow(`SELECT COUNT(e.id),MAX(e.id) FROM routes r JOIN sessions s ON s.id=r.from_session JOIN relay_events e ON e.source_key=`+relaySourceKey+` AND e.id>r.event_cursor WHERE r.id=?`, id).Scan(&skipped, &latest)
	if err != nil {
		return 0, err
	}
	if _, err := tx.Exec(`UPDATE routes SET paused_at_ms=0,last_error='',failed=0,event_cursor=MAX(event_cursor,?),last_goal_key=CASE WHEN ?<>'' THEN ? ELSE last_goal_key END WHERE id=? AND from_session=?`, latest.Int64, goalKey, goalKey, id, from); err != nil {
		return 0, err
	}
	return skipped, tx.Commit()
}

func (r *Registry) EditRelayRoute(id int64, edit RelayEdit) error {
	if edit.Empty() {
		return fmt.Errorf("nothing to change; name a destination, pattern, once or handoff")
	}
	if edit.Handoff != nil && *edit.Handoff != HandoffTurnFinished && *edit.Handoff != HandoffGoalCompleted {
		return fmt.Errorf("handoff must be turn_finished or goal_completed")
	}
	if edit.Pattern != nil {
		if _, err := regexp.Compile(*edit.Pattern); err != nil {
			return fmt.Errorf("invalid relay pattern: %w", err)
		}
	}
	tx, err := r.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	from, _, err := openRelayTx(tx, id)
	if err != nil {
		return err
	}
	if edit.ToSession != nil {
		to := *edit.ToSession
		if to == from {
			return fmt.Errorf("relay route cannot target its source")
		}
		var cycle int
		err := tx.QueryRow(`
			WITH RECURSIVE reachable(id) AS (
				SELECT to_session FROM routes WHERE from_session=? AND active=1 AND id<>?
				UNION
				SELECT routes.to_session FROM routes JOIN reachable ON routes.from_session=reachable.id WHERE routes.active=1 AND routes.id<>?
			)
			SELECT COUNT(*) FROM reachable WHERE id=?`, to, id, id, from).Scan(&cycle)
		if err != nil {
			return err
		}
		if cycle > 0 {
			return fmt.Errorf("relay route would create a cycle")
		}
	}
	var once any
	if edit.Once != nil {
		once = b2i(*edit.Once)
	}
	_, err = tx.Exec(`UPDATE routes SET to_session=COALESCE(?,to_session),pattern=COALESCE(?,pattern),once_only=COALESCE(?,once_only),handoff=COALESCE(?,handoff),last_error='',failed=0 WHERE id=?`, edit.ToSession, edit.Pattern, once, edit.Handoff, id)
	if err != nil {
		return err
	}
	return tx.Commit()
}
