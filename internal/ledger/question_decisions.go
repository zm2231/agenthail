package ledger

import (
	"encoding/json"
	"fmt"
	"slices"
	"strings"
	"time"
)

type DecisionKind string

const (
	DecidesSpending   DecisionKind = "spending"
	DecidesUserFacing DecisionKind = "user-facing"
	DecidesFeature    DecisionKind = "feature"
	DecidesIntent     DecisionKind = "intent"
	DecidesRoutine    DecisionKind = "routine"
)

type Decider string

const (
	DecidedByPerson Decider = "person"
	DecidedByLead   Decider = "lead"
)

const QuestionDismissed QuestionState = "dismissed"

const (
	EventQuestionRevised   EventType = "question.revised"
	EventQuestionComment   EventType = "question.comment"
	EventQuestionDismissed EventType = "question.dismissed"
)

type QuestionAction string

const (
	QuestionAsk     QuestionAction = "ask"
	QuestionRevise  QuestionAction = "revise"
	QuestionComment QuestionAction = "comment"
	QuestionDismiss QuestionAction = "dismiss"
	QuestionDecide  QuestionAction = "decide"
)

type DecisionOption struct {
	Label string `json:"label"`
	Does  string `json:"does,omitempty"`
}

type ViewPin struct {
	SessionID string `json:"sessionId"`
	Name      string `json:"name"`
	Version   int    `json:"version"`
}

type QuestionRevision struct {
	Revision       int              `json:"revision"`
	Text           string           `json:"text"`
	Recommendation string           `json:"recommendation"`
	Options        []DecisionOption `json:"options,omitempty"`
	Views          []ViewPin        `json:"views,omitempty"`
	Changed        string           `json:"changed,omitempty"`
	Answers        []string         `json:"answers,omitempty"`
	By             string           `json:"by"`
	At             time.Time        `json:"at"`
}

type QuestionNote struct {
	ID       string    `json:"id"`
	Revision int       `json:"revision"`
	View     *ViewPin  `json:"view,omitempty"`
	Quote    string    `json:"quote,omitempty"`
	Text     string    `json:"text"`
	By       string    `json:"by"`
	At       time.Time `json:"at"`
	Resolved bool      `json:"resolved,omitempty"`
}

type Dismissal struct {
	Reason string    `json:"reason"`
	By     string    `json:"by"`
	At     time.Time `json:"at"`
}

type QuestionRevisedPayload struct {
	QuestionID string           `json:"questionId"`
	Revision   QuestionRevision `json:"revision"`
}

type QuestionCommentPayload struct {
	QuestionID string       `json:"questionId"`
	Comment    QuestionNote `json:"comment"`
}

type QuestionDismissedPayload struct {
	QuestionID string `json:"questionId"`
	Reason     string `json:"reason"`
	By         string `json:"by"`
}

func (k DecisionKind) forPerson() bool {
	return k == DecidesSpending || k == DecidesUserFacing || k == DecidesFeature || k == DecidesIntent
}

func (k DecisionKind) needsScoping() bool {
	return k == DecidesSpending || k == DecidesUserFacing || k == DecidesFeature
}

func (q Question) OpenComments() []QuestionNote {
	var out []QuestionNote
	for _, c := range q.Comments {
		if c.Revision == q.Revision && !c.Resolved {
			out = append(out, c)
		}
	}
	return out
}

func (req QuestionRequest) decision(q *Question, b *Board) error {
	kind := DecisionKind(strings.TrimSpace(string(req.Decides)))
	switch kind {
	case DecidesSpending, DecidesUserFacing, DecidesFeature, DecidesIntent, DecidesRoutine:
	default:
		return refuse("unknown --decides %q; use spending, user-facing, feature, intent or routine", req.Decides)
	}
	q.Decides = kind
	q.Decider = DecidedByLead
	if kind.forPerson() {
		q.Decider = DecidedByPerson
	}
	options, err := normalOptions(req.Options)
	if err != nil {
		return err
	}
	q.Options = options
	if kind.needsScoping() {
		item := b.workItems[req.To]
		if item == nil {
			return refuse("a %s decision rests on the work item that scoped it; --to <item>", kind)
		}
		if missing := b.scopeMissing(item); len(missing) > 0 {
			return refuse("%s is not scoped yet, so a %s decision cannot rest on it; it still needs %s", item.ID, kind, strings.Join(missing, "; "))
		}
		if len(req.Views) == 0 {
			return refuse("a %s decision shows what it rests on: name at least one view", kind)
		}
	}
	views, err := normalViews(req.Views)
	if err != nil {
		return err
	}
	q.Views = views
	if kind == DecidesSpending {
		q.Kind, q.DefaultAnswer = QuestionOutward, OutwardDefault
	} else if q.Kind == "" {
		q.Kind = QuestionScope
	}
	return nil
}

func normalOptions(in []DecisionOption) ([]DecisionOption, error) {
	var out []DecisionOption
	for _, o := range in {
		o = DecisionOption{Label: strings.TrimSpace(o.Label), Does: strings.TrimSpace(o.Does)}
		if o.Label == "" {
			return nil, refuse("an option needs its label")
		}
		if slices.ContainsFunc(out, func(have DecisionOption) bool { return strings.EqualFold(have.Label, o.Label) }) {
			return nil, refuse("two options are both %q", o.Label)
		}
		out = append(out, o)
	}
	return out, nil
}

func normalViews(in []ViewPin) ([]ViewPin, error) {
	var out []ViewPin
	for _, v := range in {
		v = ViewPin{SessionID: strings.TrimSpace(v.SessionID), Name: strings.TrimSpace(v.Name), Version: v.Version}
		if v.SessionID == "" || v.Name == "" || v.Version <= 0 {
			return nil, refuse("a view is {sessionId, name, version}, pinned at the version shown")
		}
		out = append(out, v)
	}
	return out, nil
}

func (s *Store) ActOnQuestion(req QuestionRequest, now time.Time) (Question, error) {
	if req.Action == "" || req.Action == QuestionAsk {
		return s.AskQuestion(req, now)
	}
	if req.ProjectKey == "" || req.SessionID == "" {
		return Question{}, refuse("project and acting session are required")
	}
	board, release, err := s.lockBoard(req.ProjectKey)
	if err != nil {
		return Question{}, err
	}
	defer release()
	tx, err := s.begin(req.ProjectKey)
	if err != nil {
		return Question{}, err
	}
	defer tx.Rollback()
	q := board.questions[req.QuestionID]
	if q == nil {
		return Question{}, refuse("%q is not a question in %s", req.QuestionID, req.ProjectKey)
	}
	if q.State != QuestionOpen {
		return Question{}, refuse("%s is already %s", q.ID, q.State)
	}
	typ, payload, err := planQuestionAction(req, q)
	if err != nil {
		return Question{}, err
	}
	data, err := json.Marshal(payload)
	if err != nil {
		return Question{}, err
	}
	event := Event{ProjectKey: req.ProjectKey, Type: typ, Payload: data, ActorSessionID: req.SessionID, CreatedAt: now.UTC().Truncate(time.Second)}
	if _, err := insertEvent(tx, `INSERT`, event); err != nil {
		return Question{}, err
	}
	if err := tx.Commit(); err != nil {
		return Question{}, err
	}
	after := q.clone()
	at := event.CreatedAt
	switch typ {
	case EventQuestionRevised:
		r := payload.(QuestionRevisedPayload).Revision
		r.At = at
		after.applyRevision(r)
	case EventQuestionComment:
		c := payload.(QuestionCommentPayload).Comment
		c.At = at
		after.Comments = append(after.Comments, c)
	case EventQuestionDismissed:
		p := payload.(QuestionDismissedPayload)
		after.State, after.Dismissed = QuestionDismissed, &Dismissal{Reason: p.Reason, By: p.By, At: at}
	case EventQuestionRes:
		p := payload.(QuestionResolvedPayload)
		after.State, after.Answer, after.AnsweredRevision, after.DecidedBy, after.Reason, after.Basis = QuestionAnswered, p.Answer, p.Revision, p.By, p.Reason, p.Basis
	}
	return after, nil
}

func planQuestionAction(req QuestionRequest, q *Question) (EventType, any, error) {
	switch req.Action {
	case QuestionRevise:
		if req.SessionID != q.OwnerSessionID {
			return "", nil, refuse("%s was asked by %s; only the asker revises it", q.ID, q.OwnerSessionID)
		}
		changed := strings.TrimSpace(req.Changed)
		if changed == "" {
			return "", nil, refuse("a revision says what changed since revision %d", q.Revision)
		}
		text, rec := strings.TrimSpace(req.Text), strings.TrimSpace(req.Recommendation)
		if text == "" {
			text = q.Text
		}
		if rec == "" {
			rec = q.Recommendation
		}
		options, err := normalOptions(req.Options)
		if err != nil {
			return "", nil, err
		}
		if options == nil {
			options = q.Options
		}
		views, err := normalViews(req.Views)
		if err != nil {
			return "", nil, err
		}
		if views == nil {
			views = q.Views
		}
		for _, id := range req.Answers {
			if !slices.ContainsFunc(q.Comments, func(c QuestionNote) bool { return c.ID == id }) {
				return "", nil, refuse("%s has no comment %s", q.ID, id)
			}
		}
		return EventQuestionRevised, QuestionRevisedPayload{QuestionID: q.ID, Revision: QuestionRevision{
			Revision: q.Revision + 1, Text: text, Recommendation: rec, Options: options, Views: views, Changed: changed, Answers: req.Answers, By: req.SessionID,
		}}, nil
	case QuestionComment:
		text := strings.TrimSpace(req.Comment)
		if text == "" {
			return "", nil, refuse("a comment needs its text")
		}
		revision := req.Revision
		if revision == 0 {
			revision = q.Revision
		}
		if revision != q.Revision {
			return "", nil, refuse("%s is at revision %d; a comment is on the revision shown, and %d is stale", q.ID, q.Revision, revision)
		}
		note := QuestionNote{ID: fmt.Sprintf("%s-n%d", ShortID(q.ID), len(q.Comments)+1), Revision: revision, Quote: strings.TrimSpace(req.Quote), Text: text, By: req.actor()}
		if req.View != nil {
			views, err := normalViews([]ViewPin{*req.View})
			if err != nil {
				return "", nil, err
			}
			if !slices.Contains(q.Views, views[0]) {
				return "", nil, refuse("%s revision %d does not show view %s v%d", q.ID, q.Revision, views[0].Name, views[0].Version)
			}
			note.View = &views[0]
		}
		return EventQuestionComment, QuestionCommentPayload{QuestionID: q.ID, Comment: note}, nil
	case QuestionDismiss:
		reason := strings.TrimSpace(req.Reason)
		if reason == "" {
			return "", nil, refuse("dismissing %s needs the reason; the asker is told it", q.ID)
		}
		if !req.ByPerson && req.SessionID != q.OwnerSessionID && !(req.AsLead && q.Decider == DecidedByLead) {
			return "", nil, refuse("%s is dismissed by the person, its asker or, for a routine decision, the project's lead", q.ID)
		}
		if req.Revision != 0 && req.Revision != q.Revision {
			return "", nil, refuse("%s is at revision %d now; read it again before dismissing it", q.ID, q.Revision)
		}
		return EventQuestionDismissed, QuestionDismissedPayload{QuestionID: q.ID, Reason: reason, By: req.actor()}, nil
	case QuestionDecide:
		if q.Decider != DecidedByLead {
			return "", nil, refuse("%s is the person's to decide; the lead decides only routine questions", q.ID)
		}
		if !req.AsLead {
			return "", nil, refuse("only the project's lead decides %s, with asLead", q.ID)
		}
		if req.Revision != 0 && req.Revision != q.Revision {
			return "", nil, refuse("%s is at revision %d; revision %d is stale", q.ID, q.Revision, req.Revision)
		}
		answer, reason := strings.TrimSpace(req.Answer), strings.TrimSpace(req.Reason)
		var basis []string
		for _, ref := range req.Basis {
			if ref = strings.TrimSpace(ref); ref != "" {
				basis = append(basis, ref)
			}
		}
		if answer == "" || reason == "" || len(basis) == 0 {
			return "", nil, refuse("a lead decision needs the answer, the reason and its basis: the evidence, views or items it rests on")
		}
		if len(q.Options) > 0 && !slices.ContainsFunc(q.Options, func(o DecisionOption) bool { return strings.EqualFold(o.Label, answer) }) {
			return "", nil, refuse("%q is not one of %s's options", answer, q.ID)
		}
		if open := q.OpenComments(); len(open) > 0 {
			return "", nil, refuse("%s has %d open comment(s) on revision %d; revise it first", q.ID, len(open), q.Revision)
		}
		return EventQuestionRes, QuestionResolvedPayload{QuestionID: q.ID, Answer: answer, Revision: q.Revision, By: req.SessionID, Reason: reason, Basis: basis}, nil
	}
	return "", nil, refuse("unknown question action %q; use ask, revise, comment, dismiss or decide", req.Action)
}

func (q *Question) applyRevision(r QuestionRevision) {
	q.Revision, q.Text, q.Recommendation, q.Options, q.Views = r.Revision, r.Text, r.Recommendation, r.Options, r.Views
	q.Revisions = append(q.Revisions, r)
	for i := range q.Comments {
		if slices.Contains(r.Answers, q.Comments[i].ID) {
			q.Comments[i].Resolved = true
		}
	}
}

func (b *Board) applyQuestionRevised(event Event) error {
	var p QuestionRevisedPayload
	if err := json.Unmarshal(event.Payload, &p); err != nil {
		return err
	}
	q := b.questions[p.QuestionID]
	if q == nil || q.State != QuestionOpen {
		return nil
	}
	p.Revision.At = event.CreatedAt
	q.applyRevision(p.Revision)
	return nil
}

func (b *Board) applyQuestionComment(event Event) error {
	var p QuestionCommentPayload
	if err := json.Unmarshal(event.Payload, &p); err != nil {
		return err
	}
	q := b.questions[p.QuestionID]
	if q == nil {
		return nil
	}
	p.Comment.At = event.CreatedAt
	q.Comments = append(q.Comments, p.Comment)
	return nil
}

func (b *Board) applyQuestionDismissed(event Event) error {
	var p QuestionDismissedPayload
	if err := json.Unmarshal(event.Payload, &p); err != nil {
		return err
	}
	q := b.questions[p.QuestionID]
	if q == nil || q.State != QuestionOpen {
		return nil
	}
	q.State, q.Dismissed = QuestionDismissed, &Dismissal{Reason: p.Reason, By: p.By, At: event.CreatedAt}
	b.withdrawQuestionCuts(q.ID)
	return nil
}

func (s *Store) askDecision(req QuestionRequest, now time.Time) (Question, error) {
	text, rec := strings.TrimSpace(req.Text), strings.TrimSpace(req.Recommendation)
	switch {
	case req.ProjectKey == "" || req.SessionID == "":
		return Question{}, refuse("project and asking session are required")
	case text == "" || req.To == "":
		return Question{}, refuse("a decision needs --to <goal|ask|clause|item|project> and its text")
	case rec == "":
		return Question{}, refuse("a decision needs --recommendation: the answer you suggest")
	case req.DeadlineMs != 0 && req.DeadlineMs <= now.UnixMilli():
		return Question{}, refuse("a decision's --deadline, when it has one, is in the future")
	}
	board, release, err := s.lockBoard(req.ProjectKey)
	if err != nil {
		return Question{}, err
	}
	defer release()
	tx, err := s.begin(req.ProjectKey)
	if err != nil {
		return Question{}, err
	}
	defer tx.Rollback()
	q := Question{Target: req.To, Kind: req.Kind, Text: text, Recommendation: rec, DefaultAnswer: strings.TrimSpace(req.DefaultAnswer), DeadlineMs: req.DeadlineMs,
		OwnerSessionID: req.SessionID, State: QuestionOpen}
	if err := req.decision(&q, board); err != nil {
		return Question{}, err
	}
	if q.GoalID, err = board.targetGoal(req.To); err != nil {
		return Question{}, err
	}
	if q.ID, err = (&idIssuer{q: tx, projectKey: req.ProjectKey}).next(EventQuestion, "Q"); err != nil {
		return Question{}, err
	}
	data, err := json.Marshal(QuestionPayload{
		QuestionID: q.ID, Target: q.Target, GoalID: q.GoalID, Kind: q.Kind, Text: q.Text, Recommendation: q.Recommendation,
		DefaultAnswer: q.DefaultAnswer, DeadlineMs: q.DeadlineMs, OwnerSessionID: q.OwnerSessionID,
		Decides: q.Decides, Decider: q.Decider, Options: q.Options, Views: q.Views,
	})
	if err != nil {
		return Question{}, err
	}
	if _, err := insertEvent(tx, `INSERT`, Event{ProjectKey: req.ProjectKey, Type: EventQuestion, Payload: data, ActorSessionID: req.SessionID, CreatedAt: now.UTC()}); err != nil {
		return Question{}, err
	}
	q.Revision = 1
	q.Revisions = []QuestionRevision{{Revision: 1, Text: q.Text, Recommendation: q.Recommendation, Options: q.Options, Views: q.Views, By: q.OwnerSessionID, At: now.UTC().Truncate(time.Second)}}
	return q, tx.Commit()
}

func (q *Question) clone() Question {
	c := *q
	c.Options, c.Views, c.Basis = slices.Clone(q.Options), slices.Clone(q.Views), slices.Clone(q.Basis)
	c.Revisions = make([]QuestionRevision, len(q.Revisions))
	for i, r := range q.Revisions {
		r.Options, r.Views, r.Answers = slices.Clone(r.Options), slices.Clone(r.Views), slices.Clone(r.Answers)
		c.Revisions[i] = r
	}
	c.Comments = make([]QuestionNote, len(q.Comments))
	for i, n := range q.Comments {
		if n.View != nil {
			v := *n.View
			n.View = &v
		}
		c.Comments[i] = n
	}
	if q.Dismissed != nil {
		d := *q.Dismissed
		c.Dismissed = &d
	}
	if len(q.Revisions) == 0 {
		c.Revisions = nil
	}
	if len(q.Comments) == 0 {
		c.Comments = nil
	}
	return c
}

const PersonActor = "person"

func (req QuestionRequest) actor() string {
	if req.ByPerson {
		return PersonActor
	}
	return req.SessionID
}
