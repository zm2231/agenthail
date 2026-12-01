package daemon

import (
	"time"

	"github.com/zm2231/agenthail/internal/registry"
)

// judgedAskRequired is the least needs score, of the whole reply or its ending, at which a turn that ended through
// end_turn without waitingOn reads as asking. Below it, on recorded turns, are replies that wait for an event ("idle
// until the lead says #1442 merged"), say a question was already sent, or report work in progress.
const judgedAskRequired = 0.5

const unaskedNoticePrefix = "turn-unasked:"

func unaskedNoticeKey(sessionID, turnID string) string {
	return unaskedNoticePrefix + sessionID + ":" + turnID
}

const unaskedNotice = "[agenthail] Your last reply reads as asking for a decision, but your end_turn gave no waitingOn, so no one was asked and nothing waits on it. " +
	"If work stops until someone decides, ask with agenthail_ask, or end your turn again with waitingOn. If it does not, carry on."

// tellUnaskedQuestion tells the agent of a turn that called end_turn without waitingOn or until, when the judge reads its reply as
// asking, that no one was asked, since such a turn never waits on anyone. Only a turn judged within staleCompletionAge
// of its end is told, since the notice wakes the session. It tells it once per turn, and only while that
// turn is still the session's last with none running, so the next turn to open is the one the notice starts. That turn,
// the one after a told turn, is never told, so an agent that answers the notice in prose is not told twice in a row,
// however the notice reached it. A turn the person typed is not told: they are at the session reading the reply.
func (d *Daemon) tellUnaskedQuestion(judgment registry.TurnJudgment) {
	if time.Since(judgment.EndedAt) > staleCompletionAge || judgment.Headline == "" || judgment.Error != "" || judgment.State != turnWaitingPerson || judgment.Facts.Typed || max(judgment.Needs, judgment.NeedsTail) < judgedAskRequired {
		return
	}
	end, found, err := d.Registry.CompletedTurnEnd(judgment.SessionID, judgment.TurnID)
	if err != nil || !found || end.WaitingOn != "" || end.Event != nil {
		return
	}
	runtime, found, err := d.Registry.RuntimeState(judgment.SessionID)
	if err != nil || !found || runtime.CompletedTurnID != judgment.TurnID || runtime.ActiveTurnID != "" {
		return
	}
	session, err := d.Registry.Session(judgment.SessionID)
	if err != nil || session.Delegated() {
		return
	}
	previous, err := d.Registry.PreviousTurn(session.ID, judgment.TurnID)
	if err != nil {
		d.log.Printf("turn judge: read the turn before %s turn %s: %s", d.resolveDisplay(session.ID), judgment.TurnID, err)
		return
	}
	if previous != "" {
		if told, err := d.Registry.DeliveryKeyUsed(unaskedNoticeKey(session.ID, previous)); err != nil || told {
			return
		}
	}
	if _, err := d.sendNotice(noticeRecipient{sessionID: session.ID, role: "asker"}, unaskedNotice, unaskedNoticeKey(session.ID, judgment.TurnID)); err != nil {
		d.log.Printf("turn judge: tell %s its question reached no one: %s", d.resolveDisplay(session.ID), err)
	}
}
