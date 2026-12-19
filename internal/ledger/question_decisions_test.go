package ledger_test

import (
	"errors"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/ledger"
)

func act(t *testing.T, s *ledger.Store, req ledger.QuestionRequest) ledger.Question {
	t.Helper()
	if req.ProjectKey == "" {
		req.ProjectKey = project
	}
	if req.SessionID == "" {
		req.SessionID = "worker"
	}
	q, err := s.ActOnQuestion(req, time.Now())
	if err != nil {
		t.Fatalf("question %+v: %v", req, err)
	}
	return q
}

func actRefused(t *testing.T, s *ledger.Store, req ledger.QuestionRequest, want string) {
	t.Helper()
	if req.ProjectKey == "" {
		req.ProjectKey = project
	}
	if req.SessionID == "" {
		req.SessionID = "worker"
	}
	_, err := s.ActOnQuestion(req, time.Now())
	var refusal *ledger.Refusal
	if !errors.As(err, &refusal) || !strings.Contains(refusal.Reason, want) {
		t.Fatalf("question %+v: want refusal containing %q, got %v", req, want, err)
	}
}

var methodView = ledger.ViewPin{SessionID: "worker", Name: "method", Version: 3}

func scopedRun(t *testing.T, s *ledger.Store) string {
	t.Helper()
	runAsk(t, s)
	id := work(t, s, ledger.WorkRequest{Action: ledger.WorkAdd, ClauseID: "widget-C1", Text: "full corpus run", Fields: ledger.WorkFields{Type: ledger.WorkModelRun}}).Item.ID
	work(t, s, ledger.WorkRequest{Action: ledger.WorkClaim, ItemID: id, SessionID: "worker"})
	scopeAll(t, s, id, "worker")
	return id
}

func TestASpendingDecisionRestsOnAScopedItemAndShowsItsViews(t *testing.T) {
	s := newStore(t)
	runAsk(t, s)
	unscoped := work(t, s, ledger.WorkRequest{Action: ledger.WorkAdd, ClauseID: "widget-C1", Text: "run", Fields: ledger.WorkFields{Type: ledger.WorkModelRun}}).Item.ID
	ask := ledger.QuestionRequest{Decides: ledger.DecidesSpending, To: unscoped, Text: "Run the full corpus?", Recommendation: "run it", Views: []ledger.ViewPin{methodView}}
	actRefused(t, s, ask, "is not scoped yet")
	work(t, s, ledger.WorkRequest{Action: ledger.WorkClaim, ItemID: unscoped, SessionID: "worker"})
	scopeAll(t, s, unscoped, "worker")
	noViews := ask
	noViews.Views = nil
	actRefused(t, s, noViews, "name at least one view")
	actRefused(t, s, ledger.QuestionRequest{Decides: "vibes", To: unscoped, Text: "x", Recommendation: "y"}, "unknown --decides")

	q := act(t, s, ask)
	if q.Decider != ledger.DecidedByPerson || q.Kind != ledger.QuestionOutward || q.DefaultAnswer != ledger.OutwardDefault || q.Revision != 1 || q.DeadlineMs != 0 {
		t.Fatalf("decision = %+v", q)
	}
	if q.Expired(time.Now().Add(1000 * time.Hour)) {
		t.Fatal("a decision with no deadline never expires")
	}
	if got := question(t, s, q.ID); got.Revision != 1 || len(got.Revisions) != 1 || got.Views[0] != methodView {
		t.Fatalf("on the board = %+v", got)
	}
}

func TestACommentIsAnsweredByARevisionBeforeTheDecisionIsTaken(t *testing.T) {
	s := newStore(t)
	item := scopedRun(t, s)
	q := act(t, s, ledger.QuestionRequest{Decides: ledger.DecidesSpending, To: item, Text: "Run the full corpus?", Recommendation: "run it", Views: []ledger.ViewPin{methodView},
		Options: []ledger.DecisionOption{{Label: "Run it", Does: "spends about 40 dollars"}, {Label: "Speech only", Does: "narrows the claim"}}})

	actRefused(t, s, ledger.QuestionRequest{Action: ledger.QuestionComment, QuestionID: q.ID, SessionID: "person"}, "needs its text")
	actRefused(t, s, ledger.QuestionRequest{Action: ledger.QuestionComment, QuestionID: q.ID, SessionID: "person", Comment: "x", View: &ledger.ViewPin{SessionID: "worker", Name: "method", Version: 2}}, "does not show view")
	note := act(t, s, ledger.QuestionRequest{Action: ledger.QuestionComment, QuestionID: q.ID, SessionID: "person", Comment: "show me the sources it can't open",
		View: &methodView, Quote: "The reader opens full text for every source."})
	commentID := note.Comments[0].ID

	capture(t, s, project, "claude-prompt:7", "run it")
	refused(t, s, ledger.AttachRequest{UtteranceID: "claude-prompt:7", As: ledger.AsAnswers, To: q.ID}, "open comment")

	actRefused(t, s, ledger.QuestionRequest{Action: ledger.QuestionRevise, QuestionID: q.ID, SessionID: "someone", Changed: "x"}, "only the asker revises it")
	actRefused(t, s, ledger.QuestionRequest{Action: ledger.QuestionRevise, QuestionID: q.ID}, "what changed")
	gaps := ledger.ViewPin{SessionID: "worker", Name: "corpus-check", Version: 2}
	revised := act(t, s, ledger.QuestionRequest{Action: ledger.QuestionRevise, QuestionID: q.ID, Changed: "added the gaps table", Answers: []string{commentID}, Views: []ledger.ViewPin{methodView, gaps}})
	if revised.Revision != 2 || len(revised.OpenComments()) != 0 || !revised.Comments[0].Resolved || revised.Text != "Run the full corpus?" {
		t.Fatalf("revised = %+v", revised)
	}

	refused(t, s, ledger.AttachRequest{UtteranceID: "claude-prompt:7", As: ledger.AsAnswers, To: q.ID, Revision: 1}, "an answer to revision 1 is stale")
	attach(t, s, ledger.AttachRequest{UtteranceID: "claude-prompt:7", As: ledger.AsAnswers, To: q.ID, Revision: 2})
	got := question(t, s, q.ID)
	if got.State != ledger.QuestionAnswered || got.AnsweredRevision != 2 || len(got.Revisions) != 2 || got.Revisions[1].Changed != "added the gaps table" {
		t.Fatalf("answered = %+v", got)
	}
}

func TestADismissalKeepsItsReasonAndTheLeadDecidesOnlyRoutineQuestionsWithABasis(t *testing.T) {
	s := newStore(t)
	item := scopedRun(t, s)
	feature := act(t, s, ledger.QuestionRequest{Decides: ledger.DecidesSpending, To: item, Text: "Run?", Recommendation: "run", Views: []ledger.ViewPin{methodView}})
	actRefused(t, s, ledger.QuestionRequest{Action: ledger.QuestionDecide, QuestionID: feature.ID, SessionID: "lead", AsLead: true, Answer: "run", Reason: "r", Basis: []string{"b"}}, "the person's to decide")
	actRefused(t, s, ledger.QuestionRequest{Action: ledger.QuestionDismiss, QuestionID: feature.ID, SessionID: "person", ByPerson: true}, "needs the reason")
	actRefused(t, s, ledger.QuestionRequest{Action: ledger.QuestionDismiss, QuestionID: feature.ID, SessionID: "another-worker", Reason: "mine now"}, "dismissed by the person, its asker")
	dismissed := act(t, s, ledger.QuestionRequest{Action: ledger.QuestionDismiss, QuestionID: feature.ID, SessionID: "person", ByPerson: true, Reason: "the corpus changes next week"})
	got := question(t, s, feature.ID)
	if got.State != ledger.QuestionDismissed || got.Dismissed == nil || got.Dismissed.Reason != "the corpus changes next week" || !got.Dismissed.At.Equal(dismissed.Dismissed.At) {
		t.Fatalf("dismissed = %+v, answered with %+v", got, dismissed.Dismissed)
	}

	routine := act(t, s, ledger.QuestionRequest{Decides: ledger.DecidesRoutine, To: item, Text: "Which shard first?", Recommendation: "A",
		Options: []ledger.DecisionOption{{Label: "A"}, {Label: "B"}}})
	if routine.Decider != ledger.DecidedByLead {
		t.Fatalf("routine = %+v", routine)
	}
	actRefused(t, s, ledger.QuestionRequest{Action: ledger.QuestionDecide, QuestionID: routine.ID, SessionID: "lead", Answer: "A", Reason: "r", Basis: []string{"b"}}, "with asLead")
	actRefused(t, s, ledger.QuestionRequest{Action: ledger.QuestionDecide, QuestionID: routine.ID, SessionID: "lead", AsLead: true, Answer: "A", Reason: "smaller"}, "its basis")
	actRefused(t, s, ledger.QuestionRequest{Action: ledger.QuestionDecide, QuestionID: routine.ID, SessionID: "lead", AsLead: true, Answer: "C", Reason: "r", Basis: []string{"b"}}, "not one of")
	act(t, s, ledger.QuestionRequest{Action: ledger.QuestionDecide, QuestionID: routine.ID, SessionID: "lead", AsLead: true, Answer: "A", Reason: "shard A is smaller", Basis: []string{"view: shard-sizes v1"}})
	if got := question(t, s, routine.ID); got.State != ledger.QuestionAnswered || got.DecidedBy != "lead" || got.Reason != "shard A is smaller" || got.Basis[0] != "view: shard-sizes v1" || got.AnsweredRevision != 1 {
		t.Fatalf("lead decision = %+v", got)
	}
}
