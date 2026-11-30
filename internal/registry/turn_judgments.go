package registry

import (
	"context"
	"database/sql"
	"encoding/json"
	"time"
)

const turnJudgmentRetention = 30 * 24 * time.Hour

type TurnFacts struct {
	BackgroundRunning bool   `json:"backgroundRunning"`
	BackgroundSource  string `json:"backgroundSource,omitempty"`
	BackgroundTasks   int    `json:"backgroundTasks"`
	OpenAsks          int    `json:"openAsks"`
	ChildrenWorking   int    `json:"childrenWorking"`
	AwaitedRelays     int    `json:"awaitedRelays"`
	// Typed means the person typed the prompt that opened the turn into the session itself, so they are at it.
	Typed bool `json:"typed,omitempty"`
	// AskedOf holds where each open ask is routed: a session id or AskToPerson.
	AskedOf  []string `json:"askedOf,omitempty"`
	Awaiting []string `json:"awaiting,omitempty"`
	Children []string `json:"children,omitempty"`
}

func (f TurnFacts) Pending() bool {
	return f.BackgroundRunning || f.OpenAsks > 0 || f.ChildrenWorking > 0 || f.AwaitedRelays > 0
}

type TurnJudgment struct {
	SessionID    string             `json:"sessionId"`
	TurnID       string             `json:"turnId"`
	EndedAt      time.Time          `json:"endedAt"`
	JudgedAt     time.Time          `json:"judgedAt,omitzero"`
	Model        string             `json:"model,omitempty"`
	PromiseModel string             `json:"promiseModel,omitempty"`
	Ms           int64              `json:"ms,omitempty"`
	Promise      float64            `json:"promise"`
	Needs        float64            `json:"needs"`
	NeedsTail    float64            `json:"needsTail"`
	State        string             `json:"state,omitempty"`
	StateP       map[string]float64 `json:"stateProbabilities,omitempty"`
	Ending       string             `json:"ending"`
	Headline     string             `json:"headline,omitempty"`
	Facts        TurnFacts          `json:"facts"`
	Error        string             `json:"error,omitempty"`
	Attempts     int                `json:"attempts"`
	// Reply is what the judge reads, kept only while the turn is unjudged, so a restarted daemon can ask again.
	Reply         string    `json:"-"`
	PushedAt      time.Time `json:"pushedAt,omitzero"`
	LeadEscalated time.Time `json:"leadEscalated,omitzero"`
	// EscalationNote is why the hearer passed the wait on to the person, or why it could not act on it.
	EscalationNote string `json:"escalationNote,omitempty"`
}

func (r *Registry) TurnEndFacts(sessionID string) (TurnFacts, error) {
	var facts TurnFacts
	var err error
	if facts.AskedOf, err = queryRows(r.read, nil, scanString, `SELECT routed_to FROM asks WHERE session_id=? AND state=? ORDER BY created_at_ms,id`, sessionID, AskOpen); err != nil {
		return TurnFacts{}, err
	}
	if facts.Children, err = r.RunningChildren(sessionID); err != nil {
		return TurnFacts{}, err
	}
	if facts.Awaiting, err = queryRows(r.read, nil, scanString, `SELECT DISTINCT r.from_session FROM routes r JOIN sessions s ON s.id=r.from_session WHERE r.to_session=? AND r.active=1 AND r.once_only=1 AND `+liveLocalSession+` ORDER BY r.from_session`, sessionID); err != nil {
		return TurnFacts{}, err
	}
	facts.OpenAsks, facts.ChildrenWorking, facts.AwaitedRelays = len(facts.AskedOf), len(facts.Children), len(facts.Awaiting)
	return facts, nil
}

func (r *Registry) RecordTurnJudgment(j TurnJudgment) error {
	stateP, err := json.Marshal(j.StateP)
	if err != nil {
		return err
	}
	facts, err := json.Marshal(j.Facts)
	if err != nil {
		return err
	}
	tx, err := r.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if _, err := tx.Exec(`INSERT INTO turn_judgments(session_id, turn_id, ended_at_ms, judged_at_ms, model, promise_model, ms, promise, needs, needs_tail, state, state_json, ending, headline, facts_json, error, attempts, reply)
		VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)
		ON CONFLICT(session_id, turn_id) DO UPDATE SET ended_at_ms=excluded.ended_at_ms, judged_at_ms=excluded.judged_at_ms, model=excluded.model, promise_model=excluded.promise_model, ms=excluded.ms, promise=excluded.promise, needs=excluded.needs, needs_tail=excluded.needs_tail,
		state=excluded.state, state_json=excluded.state_json, ending=excluded.ending, headline=excluded.headline, facts_json=excluded.facts_json, error=excluded.error, attempts=excluded.attempts, reply=excluded.reply`,
		j.SessionID, j.TurnID, j.EndedAt.UnixMilli(), milliOrZero(j.JudgedAt), j.Model, j.PromiseModel, j.Ms, j.Promise, j.Needs, j.NeedsTail, j.State, string(stateP), j.Ending, j.Headline, string(facts), j.Error, j.Attempts, j.Reply); err != nil {
		return err
	}
	if _, err := tx.Exec(`DELETE FROM turn_judgments WHERE ended_at_ms<?`, j.EndedAt.Add(-turnJudgmentRetention).UnixMilli()); err != nil {
		return err
	}
	return tx.Commit()
}

const turnJudgmentColumns = `j.session_id, j.turn_id, j.ended_at_ms, j.judged_at_ms, j.model, j.promise_model, j.ms, j.promise, j.needs, j.needs_tail, j.state, j.state_json, j.ending, j.headline, j.facts_json, j.error, j.attempts, j.pushed_at_ms, j.lead_escalated_at_ms, j.escalation_note`

func scanTurnJudgment(row rowScanner) (TurnJudgment, error) {
	var j TurnJudgment
	var ended, judged, pushed, escalated int64
	var stateP, facts string
	if err := row.Scan(&j.SessionID, &j.TurnID, &ended, &judged, &j.Model, &j.PromiseModel, &j.Ms, &j.Promise, &j.Needs, &j.NeedsTail, &j.State, &stateP, &j.Ending, &j.Headline, &facts, &j.Error, &j.Attempts, &pushed, &escalated, &j.EscalationNote); err != nil {
		return TurnJudgment{}, err
	}
	j.EndedAt, j.JudgedAt, j.PushedAt = time.UnixMilli(ended).UTC(), unixMilliOrZero(judged), unixMilliOrZero(max(pushed, 0))
	j.LeadEscalated = unixMilliOrZero(escalated)
	_ = json.Unmarshal([]byte(stateP), &j.StateP)
	_ = json.Unmarshal([]byte(facts), &j.Facts)
	return j, nil
}

// ClaimTurnPush claims the push of a turn once, and only while it is still the session's last turn with none running or run after it and the row still shows the ask askID ("" for none) that the state pushed was read with. The claim is held as the negative of its time, which reads as not pushed, until ConfirmTurnPush or ReleaseTurnPush settles it.
func (r *Registry) ClaimTurnPush(sessionID, turnID, askID string, at time.Time) (bool, error) {
	result, err := r.db.Exec(`UPDATE turn_judgments SET pushed_at_ms=? WHERE session_id=? AND turn_id=? AND pushed_at_ms=0
		AND `+lastTurnStands+`
		AND COALESCE((SELECT (`+rowAsk+`) FROM (SELECT ? AS session_id) s),'')=?`, -at.UnixMilli(), sessionID, turnID, sessionID, turnID, sessionID, askID)
	if err != nil {
		return false, err
	}
	claimed, err := result.RowsAffected()
	return claimed == 1, err
}

// ReturnTurnJudgment gives a moved judged wait back to its hearer, only while the move still reads note.
func (r *Registry) ReturnTurnJudgment(sessionID, turnID, note string) (bool, error) {
	result, err := r.db.Exec(`UPDATE turn_judgments SET lead_escalated_at_ms=0,escalation_note='' WHERE session_id=? AND turn_id=? AND lead_escalated_at_ms<>0 AND escalation_note=?
		AND `+lastTurnStands, sessionID, turnID, note, sessionID, turnID)
	if err != nil {
		return false, err
	}
	returned, err := result.RowsAffected()
	return returned == 1, err
}

// EscalateTurnJudgment moves a judged turn's wait from its hearer to the person once, while that turn is still the session's last and none runs or ran since.
func (r *Registry) EscalateTurnJudgment(sessionID, turnID, note string, at time.Time) (bool, error) {
	result, err := r.db.Exec(`UPDATE turn_judgments SET lead_escalated_at_ms=?,escalation_note=? WHERE session_id=? AND turn_id=? AND lead_escalated_at_ms=0
		AND `+lastTurnStands, at.UnixMilli(), note, sessionID, turnID, sessionID, turnID)
	if err != nil {
		return false, err
	}
	moved, err := result.RowsAffected()
	return moved == 1, err
}

// ConfirmTurnPush settles a claim only while the judged turn's wait still stands, so a turn the session ran since the
// claim stops the push.
func (r *Registry) ConfirmTurnPush(sessionID, turnID string, claimedAt time.Time) (bool, error) {
	result, err := r.db.Exec(`UPDATE turn_judgments SET pushed_at_ms=? WHERE session_id=? AND turn_id=? AND pushed_at_ms=? AND `+lastTurnStands, claimedAt.UnixMilli(), sessionID, turnID, -claimedAt.UnixMilli(), sessionID, turnID)
	if err != nil {
		return false, err
	}
	confirmed, err := result.RowsAffected()
	return confirmed == 1, err
}

func (r *Registry) ReleaseTurnPush(sessionID, turnID string, claimedAt time.Time) error {
	_, err := r.db.Exec(`UPDATE turn_judgments SET pushed_at_ms=0 WHERE session_id=? AND turn_id=? AND pushed_at_ms=?`, sessionID, turnID, -claimedAt.UnixMilli())
	return err
}

func (r *Registry) UnjudgedTurns(maxAttempts int) ([]TurnJudgment, error) {
	return queryRows(r.read, nil, func(row rowScanner) (TurnJudgment, error) {
		var reply string
		judgment, err := scanTurnJudgment(scanThen{row, &reply})
		judgment.Reply = reply
		return judgment, err
	}, `SELECT `+turnJudgmentColumns+`, j.reply
		FROM session_runtime rt CROSS JOIN turn_judgments j ON j.session_id=rt.session_id AND j.turn_id=rt.completed_turn_id
		WHERE j.error<>'' AND (j.reply<>'' OR j.ending<>'') AND j.attempts<? ORDER BY j.ended_at_ms, j.rowid`, maxAttempts)
}

type scanThen struct {
	row  rowScanner
	more any
}

func (s scanThen) Scan(dest ...any) error { return s.row.Scan(append(dest, s.more)...) }

func (r *Registry) TurnJudgments(sessionID string, limit int) ([]TurnJudgment, error) {
	return queryRows(r.read, nil, scanTurnJudgment, `SELECT `+turnJudgmentColumns+`
		FROM turn_judgments j WHERE ?='' OR j.session_id=? ORDER BY j.ended_at_ms DESC, j.rowid DESC LIMIT ?`, sessionID, sessionID, limit)
}

func (r *Registry) CurrentTurnJudgments() (map[string]TurnJudgment, error) {
	return currentTurnJudgments(context.Background(), r.read)
}

// A judgment stands, as an end does, until the session opens or runs a turn after the one it judged; the newest bound turn is found from the newest end back, so the read does not grow with every turn ever kept.
var currentTurnJudgmentsQuery = `SELECT ` + turnJudgmentColumns + `
		FROM session_runtime rt CROSS JOIN turn_judgments j ON j.session_id=rt.session_id AND j.turn_id=rt.completed_turn_id
		WHERE rt.completed_turn_id<>'' AND rt.ran_after_completion=0
		AND NOT EXISTS (SELECT 1 FROM (SELECT started_at_ms,completed_turn_id FROM turn_ends WHERE session_id=j.session_id AND completed_turn_id<>'' ORDER BY started_at_ms DESC LIMIT 1) bound
			WHERE bound.completed_turn_id=j.turn_id AND bound.started_at_ms<(SELECT MAX(started_at_ms) FROM turn_ends WHERE session_id=j.session_id))`

func currentTurnJudgments(ctx context.Context, q interface {
	QueryContext(context.Context, string, ...any) (*sql.Rows, error)
}) (map[string]TurnJudgment, error) {
	return currentTurnJudgmentsOf(ctx, q, "")
}

func currentTurnJudgmentsOf(ctx context.Context, q askQuerier, ids string) (map[string]TurnJudgment, error) {
	query, args := currentTurnJudgmentsQuery, []any{}
	if ids != "" {
		query, args = query+` AND rt.session_id`+sessionIDsIn, append(args, ids)
	}
	rows, err := q.QueryContext(ctx, query, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := map[string]TurnJudgment{}
	for rows.Next() {
		judgment, err := scanTurnJudgment(rows)
		if err != nil {
			return nil, err
		}
		out[judgment.SessionID] = judgment
	}
	return out, rows.Err()
}
