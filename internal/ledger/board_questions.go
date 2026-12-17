package ledger

import (
	"encoding/json"
	"slices"
	"time"
)

type QuestionState string

const (
	QuestionOpen      QuestionState = "open"
	QuestionAnswered  QuestionState = "answered"
	QuestionDefaulted QuestionState = "defaulted"
)

type Question struct {
	ID             string        `json:"id"`
	Target         string        `json:"target"`
	GoalID         string        `json:"goalId,omitempty"`
	Kind           QuestionKind  `json:"kind"`
	Text           string        `json:"text"`
	Recommendation string        `json:"recommendation"`
	DefaultAnswer  string        `json:"defaultAnswer"`
	DeadlineMs     int64         `json:"deadlineMs"`
	KeepsBreadth   bool          `json:"keepsBreadth,omitempty"`
	OwnerSessionID string        `json:"ownerSessionId"`
	State          QuestionState `json:"state"`
	Escalated      bool          `json:"escalated,omitempty"`
	Answer         string        `json:"answer,omitempty"`
	AnsweredBy     string        `json:"answeredBy,omitempty"`
	Applied        bool          `json:"applied,omitempty"`

	Decides          DecisionKind       `json:"decides,omitempty"`
	Decider          Decider            `json:"decider,omitempty"`
	Options          []DecisionOption   `json:"options,omitempty"`
	Views            []ViewPin          `json:"views,omitempty"`
	Revision         int                `json:"revision,omitempty"`
	Revisions        []QuestionRevision `json:"revisions,omitempty"`
	Comments         []QuestionNote     `json:"comments,omitempty"`
	Dismissed        *Dismissal         `json:"dismissed,omitempty"`
	AnsweredRevision int                `json:"answeredRevision,omitempty"`
	DecidedBy        string             `json:"decidedBy,omitempty"`
	Reason           string             `json:"reason,omitempty"`
	Basis            []string           `json:"basis,omitempty"`
}

// AutoApplies is the never-resolve-toward-less rule: only a default declared to keep breadth applies itself.
func (q Question) AutoApplies() bool {
	return q.Kind != QuestionOutward && q.KeepsBreadth
}

func (q Question) Expired(now time.Time) bool {
	return q.State == QuestionOpen && q.DeadlineMs > 0 && now.UnixMilli() >= q.DeadlineMs
}

type TargetCut struct {
	Cut
	Target string `json:"target"`
}

func (b *Board) applyQuestion(data []byte) error {
	var p QuestionPayload
	if err := json.Unmarshal(data, &p); err != nil {
		return err
	}
	b.questions[p.QuestionID] = &Question{
		ID: p.QuestionID, Target: p.Target, GoalID: p.GoalID, Kind: p.Kind, Text: p.Text,
		Recommendation: p.Recommendation, DefaultAnswer: p.DefaultAnswer, DeadlineMs: p.DeadlineMs,
		KeepsBreadth: p.KeepsBreadth, OwnerSessionID: p.OwnerSessionID, State: QuestionOpen,
		Decides: p.Decides, Decider: p.Decider, Options: p.Options, Views: p.Views,
	}
	if p.Decides != "" {
		q := b.questions[p.QuestionID]
		q.Revision = 1
		q.Revisions = []QuestionRevision{{Revision: 1, Text: p.Text, Recommendation: p.Recommendation, Options: p.Options, Views: p.Views, By: p.OwnerSessionID}}
	}
	return nil
}

func (b *Board) applyQuestionResolved(data []byte) error {
	var p QuestionResolvedPayload
	if err := json.Unmarshal(data, &p); err != nil {
		return err
	}
	q := b.questions[p.QuestionID]
	if q == nil {
		return nil
	}
	q.State, q.Answer, q.AnsweredBy, q.Applied = QuestionAnswered, p.Answer, p.SourceUtteranceID, p.Applied
	q.AnsweredRevision, q.DecidedBy, q.Reason, q.Basis = p.Revision, p.By, p.Reason, p.Basis
	if p.Auto {
		q.State = QuestionDefaulted
	}
	b.withdrawQuestionCuts(q.ID)
	return nil
}

func (b *Board) countDefaultCut(questionID string) {
	q := b.questions[questionID]
	if q == nil {
		return
	}
	if g := b.goals[q.GoalID]; g != nil {
		g.DefaultCuts++
		return
	}
	b.projectDefaultCuts++
}

func (b *Board) ProjectDefaultCuts() int {
	b.mu.RLock()
	defer b.mu.RUnlock()
	return b.projectDefaultCuts
}

func (b *Board) withdrawQuestionCuts(questionID string) {
	withdraw := func(c *Cut) {
		if c.QuestionID == questionID && !c.Acked {
			c.Withdrawn = true
		}
	}
	for _, c := range b.clauses {
		for i := range c.Cuts {
			withdraw(&c.Cuts[i])
		}
	}
	for _, t := range b.targetCuts {
		withdraw(&t.Cut)
	}
}

func (b *Board) applyQuestionEscalated(data []byte) error {
	var p QuestionEscalatedPayload
	if err := json.Unmarshal(data, &p); err != nil {
		return err
	}
	if q := b.questions[p.QuestionID]; q != nil {
		q.Escalated = true
	}
	return nil
}

func (b *Board) Questions() []Question {
	b.mu.RLock()
	defer b.mu.RUnlock()
	out := make([]Question, 0, len(b.questions))
	for _, q := range b.questions {
		c := *q
		c.Options, c.Views, c.Revisions, c.Comments, c.Basis = slices.Clone(q.Options), slices.Clone(q.Views), slices.Clone(q.Revisions), slices.Clone(q.Comments), slices.Clone(q.Basis)
		out = append(out, c)
	}
	return out
}

func (b *Board) TargetCuts() []TargetCut {
	b.mu.RLock()
	defer b.mu.RUnlock()
	out := make([]TargetCut, 0, len(b.targetCuts))
	for _, t := range b.targetCuts {
		out = append(out, *t)
	}
	return out
}
