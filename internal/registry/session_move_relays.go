package registry

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"regexp"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
)

// MovedRelay names its target's host from the source host, which names
// itself for its own sessions.
type MovedRelay struct {
	ID          int64  `json:"id"`
	ToSession   string `json:"toSession"`
	ToHost      string `json:"toHost"`
	Pattern     string `json:"pattern"`
	Once        bool   `json:"once,omitempty"`
	Handoff     string `json:"handoff"`
	LastGoalKey string `json:"lastGoalKey,omitempty"`
	Paused      bool   `json:"paused,omitempty"`
}

func movedRelays(q rowQuerier, conversation, self string) ([]MovedRelay, error) {
	return queryRows(q, []MovedRelay{}, func(row rowScanner) (MovedRelay, error) {
		var relay MovedRelay
		var once int
		var pausedAt int64
		err := row.Scan(&relay.ID, &relay.ToSession, &relay.ToHost, &relay.Pattern, &once, &relay.Handoff, &relay.LastGoalKey, &pausedAt)
		relay.Once = once != 0
		relay.Paused = pausedAt != 0
		if relay.ToHost == "" {
			relay.ToHost = self
		}
		return relay, err
	}, `SELECT r.id,r.to_session,s.host_id,r.pattern,r.once_only,r.handoff,r.last_goal_key,r.paused_at_ms FROM routes r JOIN sessions s ON s.id=r.to_session WHERE r.from_session=? AND r.active=1 ORDER BY r.id`, conversation)
}

// relayMoveRefusal refuses a relay with a completion it has not forwarded
// yet: the target starts reading after it and would never forward it. A paused
// relay skips those completions when it resumes, so it moves as it is.
func relayMoveRefusal(q catalogQuerier, conversation string) (string, error) {
	var id int64
	err := q.QueryRow(`SELECT id FROM routes WHERE from_session=? AND active=1 AND channel_id IS NOT NULL ORDER BY id LIMIT 1`, conversation).Scan(&id)
	if err == nil {
		return fmt.Sprintf("relay #%d is tied to a channel; remove it with 'agenthail relay rm %d' first", id, id), nil
	}
	if !errors.Is(err, sql.ErrNoRows) {
		return "", err
	}
	err = q.QueryRow(`SELECT r.id FROM routes r JOIN sessions s ON s.id=r.from_session WHERE r.from_session=? AND r.active=1 AND r.paused_at_ms=0 AND EXISTS(SELECT 1 FROM relay_events e WHERE e.source_key=`+relaySourceKey+` AND e.id>r.event_cursor) ORDER BY r.id LIMIT 1`, conversation).Scan(&id)
	if err == nil {
		return fmt.Sprintf("relay #%d has a completion it has not forwarded yet; move it once the relay has caught up", id), nil
	}
	if !errors.Is(err, sql.ErrNoRows) {
		return "", err
	}
	return "", nil
}

func relaysMovingTx(tx *sql.Tx, sessions ...string) error {
	for _, session := range sessions {
		if moving, err := movingOutTx(tx, session); err != nil {
			return err
		} else if moving {
			return fmt.Errorf("relay source %s is moving; change its relays once the move has finished", session)
		}
	}
	return nil
}

func dropMovedRelaysTx(tx *sql.Tx, conversation string) error {
	key, err := relaySourceKeyOf(tx, conversation)
	if err != nil && !errors.Is(err, errNoRelayTranscript) {
		return err
	}
	if _, err := tx.Exec(`DELETE FROM routes WHERE from_session=?`, conversation); err != nil {
		return err
	}
	if err == nil {
		return dropOrphanRelaySourceTx(tx, key)
	}
	return nil
}

func dropOrphanRelaySourceTx(tx *sql.Tx, key string) error {
	orphaned := `source_key=? AND NOT EXISTS(SELECT 1 FROM routes JOIN sessions s ON s.id=routes.from_session WHERE ` + relaySourceKey + `=?)`
	for _, table := range []string{"relay_sources", "relay_events"} {
		if _, err := tx.Exec(`DELETE FROM `+table+` WHERE `+orphaned, key, key); err != nil {
			return err
		}
	}
	return nil
}

func (r *Registry) CheckMovedRelays(conversation, self string, relays []MovedRelay) error {
	for _, relay := range relays {
		if err := checkMovedRelay(r.read, conversation, self, relay); err != nil {
			return err
		}
	}
	return nil
}

func checkMovedRelay(q catalogQuerier, conversation, self string, relay MovedRelay) error {
	if err := checkMovedRelayShape(conversation, relay); err != nil {
		return err
	}
	want := relay.ToHost
	if want == self {
		want = ""
	}
	target, err := relayTargetOf(q, relay.ToSession)
	if err != nil {
		return err
	}
	if !target.known || target.host != want {
		return fmt.Errorf("relay #%d sends to session %s, which this host does not see on the host that runs it; pair that host here first", relay.ID, relay.ToSession)
	}
	if !target.served {
		return fmt.Errorf("relay #%d sends to session %s, which is gone from its host; remove it with 'agenthail relay rm %d' first", relay.ID, relay.ToSession, relay.ID)
	}
	return nil
}

type relayTarget struct {
	host   string
	known  bool
	served bool
}

// A session of this host can run without a catalog row; a paired host's has
// one until that host removes it.
func relayTargetOf(q catalogQuerier, session string) (relayTarget, error) {
	target := relayTarget{known: true}
	err := q.QueryRow(`SELECT s.host_id,s.host_id='' OR EXISTS(SELECT 1 FROM catalog_sessions cs WHERE cs.session_id=s.id) FROM sessions s WHERE s.id=?`, session).Scan(&target.host, &target.served)
	if errors.Is(err, sql.ErrNoRows) {
		return relayTarget{}, nil
	}
	return target, err
}

func checkMovedRelayShape(conversation string, relay MovedRelay) error {
	if relay.ToSession == conversation {
		return fmt.Errorf("relay #%d targets the session it relays from", relay.ID)
	}
	if relay.Handoff != HandoffTurnFinished && relay.Handoff != HandoffGoalCompleted {
		return fmt.Errorf("relay #%d has handoff %q, which this host does not know", relay.ID, relay.Handoff)
	}
	if _, err := regexp.Compile(relay.Pattern); err != nil {
		return fmt.Errorf("relay #%d has an invalid pattern: %w", relay.ID, err)
	}
	return nil
}

func insertMovedRelaysTx(tx *sql.Tx, moveID, conversation string, relays []MovedRelay, now time.Time) error {
	for _, relay := range relays {
		if err := checkMovedRelayShape(conversation, relay); err != nil {
			return err
		}
		target, err := relayTargetOf(tx, relay.ToSession)
		if err != nil {
			return err
		}
		if !target.served {
			if _, err := tx.Exec(`INSERT OR IGNORE INTO move_dropped_relays(move_id,session_id,relay_id,to_session,at_ms) VALUES(?,?,?,?,?)`, moveID, conversation, relay.ID, relay.ToSession, now.UnixMilli()); err != nil {
				return err
			}
			if _, err := tx.Exec(`INSERT INTO delivery_history(kind,session_id,route_id,result) VALUES('session-operation',?,?,?)`, conversation, relay.ID, DroppedRelay{RelayID: relay.ID, ToSession: relay.ToSession}.Reason()); err != nil {
				return err
			}
			continue
		}
		if _, err := tx.Exec(`INSERT INTO routes(from_session,to_session,pattern,once_only,handoff,last_goal_key,paused_at_ms,event_cursor) VALUES(?,?,?,?,?,?,?,COALESCE((SELECT MAX(id) FROM relay_events),0))`, conversation, relay.ToSession, relay.Pattern, b2i(relay.Once), relay.Handoff, relay.LastGoalKey, pausedAtFor(relay.Paused, now)); err != nil {
			return err
		}
	}
	return nil
}

// SeedMovedRelaySource reads the source key from session, not its record,
// which is still the source host's mirror until the move is taken.
func (r *Registry) SeedMovedRelaySource(ctx context.Context, reader surface.CompletionReader, session *surface.Session) error {
	key, err := relaySourceKeyFor(session)
	if err != nil {
		return err
	}
	for attempt := 0; ; attempt++ {
		var cursor string
		err := r.read.QueryRow(`SELECT cursor FROM relay_sources WHERE source_key=?`, key).Scan(&cursor)
		if err != nil && !errors.Is(err, sql.ErrNoRows) {
			return err
		}
		batch, err := reader.ReadCompletions(ctx, session, cursor)
		if err != nil {
			return err
		}
		err = r.captureRelayCompletionsByKey(key, cursor, batch)
		if !errors.Is(err, ErrRelayCursorMoved) || attempt == 4 {
			return err
		}
	}
}

func relaySourceKeyFor(session *surface.Session) (string, error) {
	if session.Surface != surface.KindClaude {
		return session.ID, nil
	}
	if session.Transcript == "" {
		return "", errNoRelayTranscript
	}
	return "claude:" + session.Transcript, nil
}

type DroppedRelay struct {
	MoveID    string    `json:"moveId"`
	SessionID string    `json:"sessionId"`
	RelayID   int64     `json:"relayId"`
	ToSession string    `json:"toSession"`
	At        time.Time `json:"at"`
}

func (d DroppedRelay) Reason() string {
	return fmt.Sprintf("relay #%d was not taken over: session %s, which it sends to, left this host's view during the move", d.RelayID, d.ToSession)
}

func (r *Registry) MoveDroppedRelays(moveID string) ([]DroppedRelay, error) {
	return r.droppedRelays(`WHERE move_id=?`, moveID)
}

func (r *Registry) DroppedRelays() ([]DroppedRelay, error) {
	return r.droppedRelays(``)
}

func (r *Registry) droppedRelays(where string, args ...any) ([]DroppedRelay, error) {
	return queryRows(r.read, []DroppedRelay{}, func(row rowScanner) (DroppedRelay, error) {
		var dropped DroppedRelay
		var at int64
		err := row.Scan(&dropped.MoveID, &dropped.SessionID, &dropped.RelayID, &dropped.ToSession, &at)
		dropped.At = time.UnixMilli(at).UTC()
		return dropped, err
	}, `SELECT move_id,session_id,relay_id,to_session,at_ms FROM move_dropped_relays `+where+` ORDER BY at_ms,move_id,relay_id`, args...)
}

func pausedAtFor(paused bool, now time.Time) int64 {
	if !paused {
		return 0
	}
	return now.UnixMilli()
}
