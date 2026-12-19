package daemon

import (
	"fmt"
	"strconv"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/registry"
)

func ledgerQuestionRow(board *ledger.Board, q ledger.Question) registry.LedgerQuestion {
	row := registry.LedgerQuestion{
		ID: q.ID, OwnerSessionID: q.OwnerSessionID, Text: q.Text, Recommendation: q.Recommendation, DefaultAnswer: q.DefaultAnswer,
		Answered:  q.State == ledger.QuestionAnswered || q.State == ledger.QuestionDismissed,
		Defaulted: q.State == ledger.QuestionDefaulted,
		WorkItem:  questionWorkItem(board, q),
		Decision:  q.Decides != "",
		Revision:  q.Revision,
	}
	if q.DeadlineMs > 0 {
		row.Deadline = time.UnixMilli(q.DeadlineMs)
	}
	return row
}

func decisionAskQuestion(q ledger.Question) registry.AskQuestion {
	question := registry.AskQuestion{Question: clipRunes(q.Text, registry.MaxAskQuestion)}
	options := q.Options
	if len(options) == 0 {
		options = []ledger.DecisionOption{{Label: q.Recommendation}}
	}
	for i, o := range options {
		id := strconv.Itoa(i + 1)
		question.Options = append(question.Options, registry.AskOption{ID: id, Label: clipRunes(o.Label, registry.MaxAskLabel), Does: clipRunes(o.Does, registry.MaxAskDoes)})
		if strings.EqualFold(o.Label, q.Recommendation) {
			question.Recommended = id
		}
	}
	return question
}

func (d *Daemon) raiseDecisionAsks(key string, board *ledger.Board) {
	for _, q := range board.Questions() {
		if q.Decides == "" || q.State != ledger.QuestionOpen {
			continue
		}
		ref := registry.LedgerQuestionRef(key, ledgerQuestionRow(board, q))
		if asked, err := d.Registry.AskRefExists(ref); err != nil || asked {
			continue
		}
		if host, err := d.Registry.SessionHost(q.OwnerSessionID); err != nil || host != "" {
			continue
		}
		d.raiseDecisionAsk(key, board, q, ref)
	}
}

func (d *Daemon) raiseDecisionAsk(key string, board *ledger.Board, q ledger.Question, ref string) {
	title := q.Text
	if q.Revision > 1 {
		title = fmt.Sprintf("%s (revision %d)", q.Text, q.Revision)
	}
	ask := registry.Ask{
		SessionID: q.OwnerSessionID, Origin: registry.AskOriginLedger, Title: clipRunes(ledger.ShortID(q.ID)+": "+title, registry.MaxAskTitle),
		Questions: []registry.AskQuestion{decisionAskQuestion(q)}, RoutedTo: registry.AskToPerson, Ref: ref,
	}
	if item := questionWorkItem(board, q); item != "" {
		ask.WorkItem, ask.LedgerKey = item, key
	}
	hearer, routed := d.askHearer(q.OwnerSessionID)
	if routed {
		ask.RoutedTo = hearer.sessionID
	}
	raised, err := d.Registry.RaiseAsk(ask, time.Now())
	if err != nil {
		d.log.Printf("ledger decisions: raise %s: %s", q.ID, err)
		return
	}
	if routed {
		raised = d.tellHearer(raised, hearer)
	} else {
		d.announceAsk(raised)
	}
	if err := d.Registry.MarkAskAnnounced(raised.ID, time.Now()); err != nil {
		d.log.Printf("ledger decisions: mark %s told: %s", raised.ID, err)
	}
	d.publishAsk(raised.SessionID)
}
