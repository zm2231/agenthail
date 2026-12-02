package registry

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
)

type TurnEnd struct {
	SessionID       string
	StartedAt       time.Time
	EndedAt         time.Time
	TurnID          string
	CompletedTurnID string
	Headline        string
	Next            []string
	Source          string
	WaitingOn       string
	WaitingFor      string
	WorkItem        string
	LedgerKey       string
	WaitPushed      time.Time
	LeadEscalated   time.Time
	EscalationNote  string
	// WaitOrigin is the completed turn that first ended with this wait, and WaitSince when it ended: a turn that
	// ends waiting on the same session for the same thing as the one before it, not passed on, carries that wait on.
	WaitOrigin string
	WaitSince  time.Time
	// WaitAnsweredBy are the hearers seen to have messaged the worker since WaitSince, carried on with the wait.
	WaitAnsweredBy []string
	// Event is what the turn waits on instead of someone, and EventFired when it happened or the wait ran out.
	Event      *WaitEvent
	EventFired time.Time
}

func (end TurnEnd) Repeated() bool {
	return end.WaitOrigin != "" && end.WaitOrigin != end.CompletedTurnID
}

const TurnSourceTool = "tool"

// A TurnEnd's WaitingFor is WaitForLead, a session id, or empty for the person. WaitForLead names the session's first
// hearer, resolved when read, so a wait follows a change of lead.
const WaitForLead = "lead"

// Only the newest turn without an end is kept, so a session that never ends its turns holds one row. A turn starts
// after every turn its session had before, the one it replaces included, so a start read earlier is never a later turn's.
func (r *Registry) OpenTurn(sessionID string, at time.Time) error {
	tx, err := r.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	var after int64
	if err := tx.QueryRow(`SELECT COALESCE(MAX(started_at_ms)+1,0) FROM turn_ends WHERE session_id=?`, sessionID).Scan(&after); err != nil {
		return err
	}
	if _, err := tx.Exec(`DELETE FROM turn_ends WHERE session_id=? AND ended_at_ms=0`, sessionID); err != nil {
		return err
	}
	if _, err := tx.Exec(`INSERT INTO turn_ends(session_id,started_at_ms) VALUES(?,?)`, sessionID, max(at.UnixMilli(), after)); err != nil {
		return err
	}
	if err := tx.Commit(); err != nil {
		return err
	}
	r.signalChange(ChangeTurns)
	return nil
}

// A turn has started since the last end when one was opened, the last one completed or stopped, or the runtime names another active turn; a later end of the same turn replaces the earlier one.
func (r *Registry) EndTurn(end TurnEnd, activeTurnID string, at time.Time) (TurnEnd, error) {
	next, err := json.Marshal(end.Next)
	if err != nil {
		return TurnEnd{}, err
	}
	tx, err := r.db.Begin()
	if err != nil {
		return TurnEnd{}, err
	}
	defer tx.Rollback()
	var started, ended, stopped int64
	var turnID, completed string
	err = tx.QueryRow(`SELECT started_at_ms,ended_at_ms,turn_id,completed_turn_id,stopped_at_ms FROM turn_ends WHERE session_id=? ORDER BY started_at_ms DESC LIMIT 1`, end.SessionID).Scan(&started, &ended, &turnID, &completed, &stopped)
	fresh := errors.Is(err, sql.ErrNoRows) || err == nil && (completed != "" || stopped > 0 || ended > 0 && turnID != "" && activeTurnID != "" && turnID != activeTurnID)
	switch {
	case err != nil && !errors.Is(err, sql.ErrNoRows):
		return TurnEnd{}, err
	case fresh:
		started = max(at.UnixMilli(), started+1)
		if _, err := tx.Exec(`INSERT INTO turn_ends(session_id,started_at_ms) VALUES(?,?)`, end.SessionID, started); err != nil {
			return TurnEnd{}, err
		}
	}
	origin, answeredBy, err := carriedWait(tx, end, started)
	if err != nil {
		return TurnEnd{}, err
	}
	event, err := end.Event.stored()
	if err != nil {
		return TurnEnd{}, err
	}
	if _, err := tx.Exec(`UPDATE turn_ends SET ended_at_ms=?,turn_id=?,headline=?,next_json=?,source=?,waiting_person=?,waiting_for=?,work_item=?,ledger_key=?,wait_origin_ms=?,wait_answered_by=?,wait_event=?,wait_event_fired_at_ms=0 WHERE session_id=? AND started_at_ms=?`,
		at.UnixMilli(), activeTurnID, end.Headline, string(next), end.Source, end.WaitingOn, end.WaitingFor, end.WorkItem, end.LedgerKey, origin, answeredBy, event, end.SessionID, started); err != nil {
		return TurnEnd{}, err
	}
	if err := tx.Commit(); err != nil {
		return TurnEnd{}, err
	}
	end.StartedAt, end.EndedAt, end.TurnID = time.UnixMilli(started).UTC(), time.UnixMilli(at.UnixMilli()).UTC(), activeTurnID
	return end, nil
}

// carriedWait is the start of the turn whose wait the turn started at started carries on, and when that wait was
// answered, or zeros when it waits on something new: the turn before it completed waiting on the same session for the
// same thing, and that wait was not passed on.
func carriedWait(tx *sql.Tx, end TurnEnd, started int64) (origin int64, answeredBy string, err error) {
	if end.WaitingOn == "" {
		return 0, "[]", nil
	}
	var prior int64
	err = tx.QueryRow(`SELECT started_at_ms,wait_origin_ms,wait_answered_by FROM turn_ends WHERE session_id=? AND started_at_ms<?
		AND completed_turn_id<>'' AND ended_at_ms>0 AND waiting_person=? AND waiting_for=? AND lead_escalated_at_ms=0
		AND started_at_ms=(SELECT MAX(started_at_ms) FROM turn_ends WHERE session_id=? AND started_at_ms<?)`,
		end.SessionID, started, end.WaitingOn, end.WaitingFor, end.SessionID, started).Scan(&prior, &origin, &answeredBy)
	switch {
	case errors.Is(err, sql.ErrNoRows):
		return 0, "[]", nil
	case err != nil:
		return 0, "", err
	case origin == 0:
		origin = prior
	}
	return origin, answeredBy, nil
}

// MarkWaitAnswered records hearer as having answered the wait that first ended with the completed turn origin, on
// every turn that carries it on, so a turn that ends while the answer is being read still carries it.
func (r *Registry) MarkWaitAnswered(sessionID, origin, hearer string) error {
	_, err := r.db.Exec(`UPDATE turn_ends SET wait_answered_by=json_insert(wait_answered_by,'$[#]',?1) WHERE session_id=?2 AND waiting_person<>''
		AND (completed_turn_id=?3 OR wait_origin_ms=(SELECT started_at_ms FROM turn_ends WHERE session_id=?2 AND completed_turn_id=?3))
		AND NOT EXISTS (SELECT 1 FROM json_each(turn_ends.wait_answered_by) WHERE value=?1)`, hearer, sessionID, origin)
	return err
}

// StopOpenTurn marks the newest turn of an exited session as stopped when no completion was bound to it, so it is no longer watched; a completion seen later still binds to it. seen is the session's NewestTurn read before the observer looked: a turn opened since, or a session the registry no longer holds as exited, was resumed since the observer saw it exit and keeps its turn.
func (r *Registry) StopOpenTurn(sessionID string, seen int64, at time.Time) error {
	_, err := r.db.Exec(`UPDATE turn_ends SET stopped_at_ms=? WHERE session_id=? AND completed_turn_id='' AND stopped_at_ms=0 AND started_at_ms<=?
		AND started_at_ms=(SELECT MAX(started_at_ms) FROM turn_ends WHERE session_id=?)
		AND EXISTS (SELECT 1 FROM sessions s WHERE s.id=? AND (s.ended=1 OR s.status=?))`, at.UnixMilli(), sessionID, seen, sessionID, sessionID, string(surface.StatusOffline))
	return err
}

// NewestTurn is the start of the session's newest turn, 0 when it has none; a turn opened later starts after it.
func (r *Registry) NewestTurn(sessionID string) (int64, error) {
	var newest int64
	err := r.read.QueryRow(`SELECT COALESCE(MAX(started_at_ms),0) FROM turn_ends WHERE session_id=?`, sessionID).Scan(&newest)
	return newest, err
}

// A turn opened after endedAt was started since the one that ended, so it stays open.
func (r *Registry) StopEndedTurn(sessionID string, endedAt, at time.Time) error {
	_, err := r.db.Exec(`UPDATE turn_ends SET stopped_at_ms=? WHERE session_id=? AND completed_turn_id='' AND stopped_at_ms=0 AND started_at_ms<=?
		AND started_at_ms=(SELECT MAX(started_at_ms) FROM turn_ends WHERE session_id=?)`, at.UnixMilli(), sessionID, endedAt.UnixMilli(), sessionID)
	return err
}

func (r *Registry) MarkTurnTyped(sessionID string, typed bool) error {
	mark := 0
	if typed {
		mark = 1
	}
	_, err := r.db.Exec(`UPDATE turn_ends SET typed=? WHERE session_id=? AND ended_at_ms=0 AND completed_turn_id='' AND started_at_ms=(SELECT MAX(started_at_ms) FROM turn_ends WHERE session_id=?)`, mark, sessionID, sessionID)
	return err
}

func (r *Registry) TurnTyped(sessionID, completedTurnID string) (bool, error) {
	var typed int
	err := r.read.QueryRow(`SELECT typed FROM turn_ends WHERE session_id=? AND completed_turn_id=? ORDER BY started_at_ms DESC LIMIT 1`, sessionID, completedTurnID).Scan(&typed)
	if errors.Is(err, sql.ErrNoRows) {
		return false, nil
	}
	return typed != 0, err
}

// BindTurnCompletion gives a completion to the newest turn opened by the time it completed, so a completion seen only after the next turn opened stays with its own turn. A surface that states the time only to the precision given (Codex: whole seconds) may name a time before its own turn opened; then the oldest unbound turn opened within that precision takes it. A zero completedAt means the surface didn't say, and the newest turn takes it.
func (r *Registry) BindTurnCompletion(sessionID, completedTurnID string, completedAt time.Time, precision time.Duration) error {
	if completedAt.IsZero() {
		_, err := r.db.Exec(`UPDATE turn_ends SET completed_turn_id=? WHERE session_id=? AND completed_turn_id='' AND started_at_ms=(SELECT MAX(started_at_ms) FROM turn_ends WHERE session_id=?)`, completedTurnID, sessionID, sessionID)
		return err
	}
	tx, err := r.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	at := completedAt.UnixMilli()
	var started int64
	var bound string
	err = tx.QueryRow(`SELECT started_at_ms,completed_turn_id FROM turn_ends WHERE session_id=? AND started_at_ms<=? ORDER BY started_at_ms DESC LIMIT 1`, sessionID, at).Scan(&started, &bound)
	switch {
	case err == nil && bound == completedTurnID:
		return nil
	case err == nil && bound == "":
	case err != nil && !errors.Is(err, sql.ErrNoRows):
		return err
	case precision <= time.Millisecond:
		return nil
	default:
		var within sql.NullInt64
		if err := tx.QueryRow(`SELECT MIN(started_at_ms) FROM turn_ends WHERE session_id=? AND completed_turn_id='' AND started_at_ms>? AND started_at_ms<?`, sessionID, at, at+precision.Milliseconds()).Scan(&within); err != nil || !within.Valid {
			return err
		}
		started = within.Int64
	}
	if _, err := tx.Exec(`UPDATE turn_ends SET completed_turn_id=? WHERE session_id=? AND started_at_ms=? AND completed_turn_id=''`, completedTurnID, sessionID, started); err != nil {
		return err
	}
	return tx.Commit()
}

func (r *Registry) CompletedTurnEnd(sessionID, completedTurnID string) (TurnEnd, bool, error) {
	rows, err := r.read.Query(`SELECT `+turnEndColumns+` FROM turn_ends te WHERE te.session_id=? AND te.completed_turn_id=? AND te.ended_at_ms>0`, sessionID, completedTurnID)
	if err != nil {
		return TurnEnd{}, false, err
	}
	ends, err := scanTurnEnds(rows)
	if err != nil || len(ends) == 0 {
		return TurnEnd{}, false, err
	}
	return ends[0], true, nil
}

// PreviousTurn is the completed turn id of the session's turn opened just before the one that completed as completedTurnID, "" when there is none.
func (r *Registry) PreviousTurn(sessionID, completedTurnID string) (string, error) {
	var previous string
	err := r.read.QueryRow(`SELECT completed_turn_id FROM turn_ends WHERE session_id=? AND started_at_ms<(
		SELECT started_at_ms FROM turn_ends WHERE session_id=? AND completed_turn_id=? ORDER BY started_at_ms DESC LIMIT 1)
		ORDER BY started_at_ms DESC LIMIT 1`, sessionID, sessionID, completedTurnID).Scan(&previous)
	if errors.Is(err, sql.ErrNoRows) {
		return "", nil
	}
	return previous, err
}

// An end stands until a newer turn is opened or a later one completes.
func (r *Registry) CurrentTurnEnds() (map[string]TurnEnd, error) {
	return currentTurnEnds(context.Background(), r.read)
}

func (r *Registry) CurrentTurnEnd(sessionID string) (TurnEnd, bool, error) {
	rows, err := r.read.Query(`SELECT `+turnEndColumns+` FROM turn_ends te WHERE te.session_id=? AND `+currentTurnEnd, sessionID)
	if err != nil {
		return TurnEnd{}, false, err
	}
	ends, err := scanTurnEnds(rows)
	if err != nil || len(ends) == 0 {
		return TurnEnd{}, false, err
	}
	return ends[0], true, nil
}

func currentTurnEnds(ctx context.Context, q interface {
	QueryContext(context.Context, string, ...any) (*sql.Rows, error)
}) (map[string]TurnEnd, error) {
	return currentTurnEndsOf(ctx, q, "")
}

func currentTurnEndsOf(ctx context.Context, q askQuerier, ids string) (map[string]TurnEnd, error) {
	query, args := currentTurnEndsQuery, []any{}
	if ids != "" {
		query, args = currentTurnEndsOfSessions, append(args, ids)
	}
	rows, err := q.QueryContext(ctx, query, args...)
	if err != nil {
		return nil, err
	}
	ends, err := scanTurnEnds(rows)
	if err != nil {
		return nil, err
	}
	out := make(map[string]TurnEnd, len(ends))
	for _, end := range ends {
		out[end.SessionID] = end
	}
	return out, nil
}

// Each session's latest turn is found first, so the read does not grow with every turn ever kept.
var (
	currentTurnEndsQuery      = currentTurnEndsSelect + `FROM sessions s` + currentTurnEndsJoin
	currentTurnEndsOfSessions = currentTurnEndsSelect + `FROM sessions s WHERE s.id` + sessionIDsIn + currentTurnEndsJoin
	currentTurnEndsSelect     = `SELECT ` + turnEndColumns + `
 FROM (SELECT s.id AS session_id,(SELECT MAX(started_at_ms) FROM turn_ends WHERE session_id=s.id) AS started_at_ms `
	currentTurnEndsJoin = `) latest
 CROSS JOIN turn_ends te ON te.session_id=latest.session_id AND te.started_at_ms=latest.started_at_ms
 WHERE te.ended_at_ms>0
 AND (te.completed_turn_id='' OR te.completed_turn_id=COALESCE((SELECT completed_turn_id FROM session_runtime WHERE session_id=te.session_id),''))
 AND ` + endsRunningNoOtherTurn
)

var currentTurnEnd = `te.ended_at_ms>0
 AND te.started_at_ms=(SELECT MAX(started_at_ms) FROM turn_ends WHERE session_id=te.session_id)
 AND (te.completed_turn_id='' OR te.completed_turn_id=COALESCE((SELECT completed_turn_id FROM session_runtime WHERE session_id=te.session_id),''))
 AND ` + endsRunningNoOtherTurn

// The end of a completed turn stands until its session runs a later turn, however that turn started: one a delivery,
// a background task's notice or the agent itself began opens no turn through the prompt hook, yet the session is
// working, not waiting. An end not yet bound to its completion stands while no other turn runs.
var endsRunningNoOtherTurn = `NOT EXISTS (SELECT 1 FROM session_runtime rt WHERE rt.session_id=te.session_id AND (te.completed_turn_id<>'' AND rt.ran_after_completion=1
 OR te.completed_turn_id='' AND rt.active_turn_id NOT IN ('','` + surface.CompactTurnID + `') AND rt.active_turn_id<>te.turn_id))`

// WaitsRunOn are the ends of sessions' last completed turns that ended waiting, not passed on, while their session runs
// a later turn: until that turn ends, it may end the same way and carry the wait on.
func (r *Registry) WaitsRunOn() (map[string]TurnEnd, error) {
	rows, err := r.read.Query(`SELECT ` + turnEndColumns + ` FROM turn_ends te JOIN session_runtime rt ON rt.session_id=te.session_id
 WHERE te.ended_at_ms>0 AND te.completed_turn_id<>'' AND te.completed_turn_id=rt.completed_turn_id AND te.waiting_person<>'' AND te.lead_escalated_at_ms=0
 AND rt.ran_after_completion=1 AND rt.active_turn_id NOT IN ('','` + surface.CompactTurnID + `')
 AND te.started_at_ms=(SELECT MAX(started_at_ms) FROM turn_ends WHERE session_id=te.session_id AND completed_turn_id<>'')
 AND NOT EXISTS (SELECT 1 FROM turn_ends later WHERE later.session_id=te.session_id AND later.started_at_ms>te.started_at_ms AND later.stopped_at_ms>0)`)
	if err != nil {
		return nil, err
	}
	ends, err := scanTurnEnds(rows)
	if err != nil {
		return nil, err
	}
	out := make(map[string]TurnEnd, len(ends))
	for _, end := range ends {
		out[end.SessionID] = end
	}
	return out, nil
}

const turnEndColumns = `te.session_id,te.started_at_ms,te.ended_at_ms,te.turn_id,te.completed_turn_id,te.headline,te.next_json,te.source,te.waiting_person,te.waiting_for,te.work_item,te.ledger_key,te.waiting_pushed_at_ms,te.lead_escalated_at_ms,te.escalation_note,te.wait_answered_by,te.wait_event,te.wait_event_fired_at_ms,
 COALESCE((SELECT o.completed_turn_id FROM turn_ends o WHERE o.session_id=te.session_id AND o.started_at_ms=te.wait_origin_ms),''),
 COALESCE((SELECT o.ended_at_ms FROM turn_ends o WHERE o.session_id=te.session_id AND o.started_at_ms=te.wait_origin_ms),0)`

func scanTurnEnds(rows *sql.Rows) ([]TurnEnd, error) {
	defer rows.Close()
	var out []TurnEnd
	for rows.Next() {
		var end TurnEnd
		var started, ended, pushed, escalated, originEnded, fired int64
		var next, answeredBy, event string
		if err := rows.Scan(&end.SessionID, &started, &ended, &end.TurnID, &end.CompletedTurnID, &end.Headline, &next, &end.Source, &end.WaitingOn, &end.WaitingFor, &end.WorkItem, &end.LedgerKey, &pushed, &escalated, &end.EscalationNote, &answeredBy, &event, &fired, &end.WaitOrigin, &originEnded); err != nil {
			return nil, err
		}
		if event != "" {
			end.Event = &WaitEvent{}
			if err := json.Unmarshal([]byte(event), end.Event); err != nil {
				return nil, err
			}
		}
		end.EventFired = unixMilliOrZero(fired)
		end.StartedAt, end.EndedAt = time.UnixMilli(started).UTC(), time.UnixMilli(ended).UTC()
		if end.WaitingOn != "" {
			end.WaitSince = end.EndedAt
			if end.WaitOrigin == "" {
				end.WaitOrigin = end.CompletedTurnID
			} else {
				end.WaitSince = time.UnixMilli(originEnded).UTC()
			}
		}
		if pushed > 0 {
			end.WaitPushed = time.UnixMilli(pushed).UTC()
		}
		end.LeadEscalated = unixMilliOrZero(escalated)
		if err := json.Unmarshal([]byte(next), &end.Next); err != nil {
			return nil, err
		}
		if err := json.Unmarshal([]byte(answeredBy), &end.WaitAnsweredBy); err != nil {
			return nil, err
		}
		out = append(out, end)
	}
	return out, rows.Err()
}

// lastTurnStands holds while the completed turn bound to its two arguments, the session and the turn, is still the
// session's last and no turn runs or ran after it: the wait it ended on still stands.
const lastTurnStands = `EXISTS (SELECT 1 FROM session_runtime WHERE session_id=? AND completed_turn_id=? AND active_turn_id='' AND ran_after_completion=0)`

// ClaimWaitPush takes the one push of a completed turn that ended waiting on the person, while that turn is still the session's last and none runs or ran since, and the session's open ask is still askID; a claim is negative until confirmed, so it never reads as pushed before the push is sent.
func (r *Registry) ClaimWaitPush(sessionID, completedTurnID, askID string, at time.Time) (bool, error) {
	result, err := r.db.Exec(`UPDATE turn_ends SET waiting_pushed_at_ms=? WHERE session_id=? AND completed_turn_id=? AND waiting_person<>'' AND waiting_pushed_at_ms=0
		AND `+lastTurnStands+`
		AND COALESCE((SELECT (`+rowAsk+`) FROM (SELECT ? AS session_id) s),'')=?`, -at.UnixMilli(), sessionID, completedTurnID, sessionID, completedTurnID, sessionID, askID)
	if err != nil {
		return false, err
	}
	claimed, err := result.RowsAffected()
	return claimed == 1, err
}

// ConfirmWaitPush settles a claim only while its turn's wait still stands, so a turn the session ran since the claim
// stops the push.
func (r *Registry) ConfirmWaitPush(sessionID, completedTurnID string, claimedAt time.Time) (bool, error) {
	result, err := r.db.Exec(`UPDATE turn_ends SET waiting_pushed_at_ms=? WHERE session_id=? AND completed_turn_id=? AND waiting_pushed_at_ms=? AND `+lastTurnStands, claimedAt.UnixMilli(), sessionID, completedTurnID, -claimedAt.UnixMilli(), sessionID, completedTurnID)
	if err != nil {
		return false, err
	}
	confirmed, err := result.RowsAffected()
	return confirmed == 1, err
}

func (r *Registry) ReleaseWaitPush(sessionID, completedTurnID string, claimedAt time.Time) error {
	_, err := r.db.Exec(`UPDATE turn_ends SET waiting_pushed_at_ms=0 WHERE session_id=? AND completed_turn_id=? AND waiting_pushed_at_ms=?`, sessionID, completedTurnID, -claimedAt.UnixMilli())
	return err
}

// ReturnTurnEnd gives a moved wait back to its hearer, only while the move still reads note.
func (r *Registry) ReturnTurnEnd(sessionID, completedTurnID, note string) (bool, error) {
	result, err := r.db.Exec(`UPDATE turn_ends SET lead_escalated_at_ms=0,escalation_note='' WHERE session_id=? AND completed_turn_id=? AND lead_escalated_at_ms<>0 AND escalation_note=?
		AND `+lastTurnStands, sessionID, completedTurnID, note, sessionID, completedTurnID)
	if err != nil {
		return false, err
	}
	returned, err := result.RowsAffected()
	return returned == 1, err
}

// EscalateTurnEnd moves a completed turn's wait from its hearer to the person once, while that turn is still the session's last and none runs or ran since.
func (r *Registry) EscalateTurnEnd(sessionID, completedTurnID, note string, at time.Time) (bool, error) {
	result, err := r.db.Exec(`UPDATE turn_ends SET lead_escalated_at_ms=?,escalation_note=? WHERE session_id=? AND completed_turn_id=? AND waiting_person<>'' AND lead_escalated_at_ms=0
		AND `+lastTurnStands, at.UnixMilli(), note, sessionID, completedTurnID, sessionID, completedTurnID)
	if err != nil {
		return false, err
	}
	moved, err := result.RowsAffected()
	return moved == 1, err
}
