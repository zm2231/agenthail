package registry

import (
	"database/sql"
	"encoding/json"
	"errors"
	"strings"
	"time"
)

// A TurnWait is the reminder state of one wait on a hearer, kept once for every turn that carries the wait on and keyed
// by the completed turn that first ended with it. QuietSince is when the hearer last had nothing new from the wait: it
// began, the hearer messaged the worker, or a snooze ended. Step counts the reminders since a snooze ended or the wait
// began; Reminders counts every reminder, so each has its own notice key.
type TurnWait struct {
	SessionID    string
	Origin       string
	QuietSince   time.Time
	Step         int
	Reminders    int
	ToldAt       time.Time
	ToldTo       string
	AnsweredAt   time.Time
	SnoozedAt    time.Time
	SnoozedUntil time.Time
	SnoozeEvent  *WaitEvent
	SnoozedBy    string
}

func (w TurnWait) Snoozed() bool {
	return !w.SnoozedAt.IsZero()
}

// OpenTurnWait reads the wait that first ended with origin. A new one is quiet from adopted, when the daemon takes it
// up, not from when its turn ended: a wait older than the build that adopts it starts the schedule then rather than
// past the point where it reaches the person.
func (r *Registry) OpenTurnWait(sessionID, origin string, adopted time.Time) (TurnWait, error) {
	if _, err := r.db.Exec(`INSERT OR IGNORE INTO turn_waits(session_id,origin_turn,quiet_since_ms) VALUES(?,?,?)`, sessionID, origin, adopted.UnixMilli()); err != nil {
		return TurnWait{}, err
	}
	wait, found, err := r.TurnWait(sessionID, origin)
	if err == nil && !found {
		err = sql.ErrNoRows
	}
	return wait, err
}

func (r *Registry) TurnWait(sessionID, origin string) (TurnWait, bool, error) {
	rows, err := r.db.Query(`SELECT `+turnWaitColumns+` FROM turn_waits WHERE session_id=? AND origin_turn=?`, sessionID, origin)
	if err != nil {
		return TurnWait{}, false, err
	}
	waits, err := scanTurnWaits(rows)
	if err != nil || len(waits) == 0 {
		return TurnWait{}, false, err
	}
	return waits[0], true, nil
}

// SnoozedTurnWaits are the waits snoozed until an event.
func (r *Registry) SnoozedTurnWaits() ([]TurnWait, error) {
	rows, err := r.read.Query(`SELECT ` + turnWaitColumns + ` FROM turn_waits WHERE snoozed_at_ms<>0 AND snooze_event<>''`)
	if err != nil {
		return nil, err
	}
	return scanTurnWaits(rows)
}

const turnWaitColumns = `session_id,origin_turn,quiet_since_ms,step,reminders,told_at_ms,told_to,answered_at_ms,snoozed_at_ms,snoozed_until_ms,snooze_event,snoozed_by`

func scanTurnWaits(rows *sql.Rows) ([]TurnWait, error) {
	defer rows.Close()
	var out []TurnWait
	for rows.Next() {
		var wait TurnWait
		var quiet, told, answered, snoozedAt, snoozedUntil int64
		var event string
		if err := rows.Scan(&wait.SessionID, &wait.Origin, &quiet, &wait.Step, &wait.Reminders, &told, &wait.ToldTo, &answered, &snoozedAt, &snoozedUntil, &event, &wait.SnoozedBy); err != nil {
			return nil, err
		}
		wait.QuietSince = time.UnixMilli(quiet).UTC()
		wait.ToldAt, wait.AnsweredAt = unixMilliOrZero(told), unixMilliOrZero(answered)
		wait.SnoozedAt, wait.SnoozedUntil = unixMilliOrZero(snoozedAt), unixMilliOrZero(snoozedUntil)
		if event != "" {
			wait.SnoozeEvent = &WaitEvent{}
			if err := json.Unmarshal([]byte(event), wait.SnoozeEvent); err != nil {
				return nil, err
			}
		}
		out = append(out, wait)
	}
	return out, rows.Err()
}

// MarkTurnWaitTold records a notice of the wait queued for hearer at at; a scheduled reminder also moves the wait a step on.
func (r *Registry) MarkTurnWaitTold(sessionID, origin, hearer string, at time.Time, reminder, scheduled bool) error {
	remind, step := 0, 0
	if reminder {
		remind = 1
	}
	if scheduled {
		step = 1
	}
	_, err := r.db.Exec(`UPDATE turn_waits SET told_at_ms=?,told_to=?,reminders=reminders+?,step=step+? WHERE session_id=? AND origin_turn=?`, at.UnixMilli(), hearer, remind, step, sessionID, origin)
	return err
}

// MarkTurnWaitAnswered records the hearer's message of at: the wait is quiet from then, and the next reminder is at least
// the second step, so a hearer that has just answered is not reminded at the first.
func (r *Registry) MarkTurnWaitAnswered(sessionID, origin string, at time.Time) error {
	_, err := r.db.Exec(`UPDATE turn_waits SET answered_at_ms=?1,quiet_since_ms=MAX(quiet_since_ms,?1),step=MAX(step,1) WHERE session_id=?2 AND origin_turn=?3`, at.UnixMilli(), sessionID, origin)
	return err
}

// SnoozeTurnWait holds the wait's reminders until until, or until event happens when one is given.
func (r *Registry) SnoozeTurnWait(sessionID, origin, by string, until time.Time, event *WaitEvent, at time.Time) (bool, error) {
	stored, err := event.stored()
	if err != nil {
		return false, err
	}
	result, err := r.db.Exec(`UPDATE turn_waits SET snoozed_at_ms=?,snoozed_until_ms=?,snooze_event=?,snoozed_by=? WHERE session_id=? AND origin_turn=?`, at.UnixMilli(), until.UnixMilli(), stored, by, sessionID, origin)
	if err != nil {
		return false, err
	}
	snoozed, err := result.RowsAffected()
	return snoozed == 1, err
}

// EndTurnWaitSnooze ends the wait's snooze once: the wait is quiet from at, back at the schedule's first step, and its
// hearer is to be reminded at once.
func (r *Registry) EndTurnWaitSnooze(sessionID, origin string, snoozedAt, at time.Time) (bool, error) {
	result, err := r.db.Exec(`UPDATE turn_waits SET snoozed_at_ms=0,snoozed_until_ms=0,snooze_event='',snoozed_by='',quiet_since_ms=?,step=0,told_at_ms=0 WHERE session_id=? AND origin_turn=? AND snoozed_at_ms=?`,
		at.UnixMilli(), sessionID, origin, snoozedAt.UnixMilli())
	if err != nil {
		return false, err
	}
	ended, err := result.RowsAffected()
	return ended == 1, err
}

// RestartTurnWait starts the wait over from at, as one its hearer is to be told of again.
func (r *Registry) RestartTurnWait(sessionID, origin string, at time.Time) error {
	_, err := r.db.Exec(`UPDATE turn_waits SET quiet_since_ms=?,step=0,told_at_ms=0,told_to='' WHERE session_id=? AND origin_turn=?`, at.UnixMilli(), sessionID, origin)
	return err
}

// PruneTurnWaits drops the waits no turn carries any longer: one stands while the session's last ended turn carries it
// on, its last completed turn is the one it began with, or a judgment of that turn stands.
func (r *Registry) PruneTurnWaits() error {
	_, err := r.db.Exec(`DELETE FROM turn_waits WHERE NOT EXISTS (
	SELECT 1 FROM turn_ends te WHERE te.session_id=turn_waits.session_id AND te.ended_at_ms>0 AND te.waiting_person<>''
	AND te.started_at_ms=(SELECT MAX(started_at_ms) FROM turn_ends WHERE session_id=te.session_id AND ended_at_ms>0)
	AND (te.completed_turn_id=turn_waits.origin_turn OR te.turn_id=turn_waits.origin_turn
		OR EXISTS (SELECT 1 FROM turn_ends o WHERE o.session_id=te.session_id AND o.started_at_ms=te.wait_origin_ms AND o.completed_turn_id=turn_waits.origin_turn)))
AND NOT EXISTS (SELECT 1 FROM session_runtime rt WHERE rt.session_id=turn_waits.session_id AND rt.completed_turn_id=turn_waits.origin_turn)`)
	return err
}

// NormalCondition is a condition's name as it is stored: trimmed, folded to lower case, its spaces collapsed.
func NormalCondition(name string) string {
	return strings.Join(strings.Fields(strings.ToLower(name)), " ")
}

type ConditionSignal struct {
	ProjectID, Name string
	At              time.Time
	By, Message     string
}

// SignalCondition records the condition's newest signal.
func (r *Registry) SignalCondition(signal ConditionSignal) error {
	_, err := r.db.Exec(`INSERT INTO conditions(project_id,name,signaled_at_ms,signaled_by,message) VALUES(?,?,?,?,?)
	ON CONFLICT(project_id,name) DO UPDATE SET signaled_at_ms=MAX(signaled_at_ms,excluded.signaled_at_ms),
	signaled_by=CASE WHEN excluded.signaled_at_ms>=signaled_at_ms THEN excluded.signaled_by ELSE signaled_by END,
	message=CASE WHEN excluded.signaled_at_ms>=signaled_at_ms THEN excluded.message ELSE message END`,
		signal.ProjectID, NormalCondition(signal.Name), signal.At.UnixMilli(), signal.By, signal.Message)
	if err == nil {
		r.signalChange(ChangeTurns)
	}
	return err
}

// Condition is the condition's newest signal; found is false when it was never signaled.
func (r *Registry) Condition(projectID, name string) (ConditionSignal, bool, error) {
	signal := ConditionSignal{ProjectID: projectID, Name: NormalCondition(name)}
	var at int64
	err := r.read.QueryRow(`SELECT signaled_at_ms,signaled_by,message FROM conditions WHERE project_id=? AND name=?`, projectID, signal.Name).Scan(&at, &signal.By, &signal.Message)
	if errors.Is(err, sql.ErrNoRows) {
		return signal, false, nil
	}
	if err != nil {
		return signal, false, err
	}
	signal.At = time.UnixMilli(at).UTC()
	return signal, true, nil
}
