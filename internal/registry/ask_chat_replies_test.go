package registry

import (
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
)

func TestAReplyLinksOnlyQuestionsWaitingOnThePersonWhenItWasSent(t *testing.T) {
	r := openTestRegistry(t)
	if err := r.RecordObservedSession(surface.Session{ID: "s1", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI}); err != nil {
		t.Fatal(err)
	}
	at := time.UnixMilli(1_800_000_000_000)
	raise := func(when time.Time) Ask {
		ask, err := r.RaiseAsk(Ask{SessionID: "s1", Origin: AskOriginAgent, Title: "Ship?", RoutedTo: AskToPerson, Questions: []AskQuestion{{Question: "Ship?", Options: []AskOption{{ID: "o0", Label: "Yes"}}}}}, when)
		if err != nil {
			t.Fatal(err)
		}
		return ask
	}
	sameBefore, withALead := raise(at), raise(at)
	if moved, err := r.RouteAsk(withALead.ID, "lead", "passed on", at); err != nil || !moved {
		t.Fatalf("moved=%v err=%v", moved, err)
	}
	mark, err := r.MarkChatReply("s1")
	if err != nil {
		t.Fatal(err)
	}
	if moved, err := r.RouteAsk(withALead.ID, AskToPerson, "escalated", at); err != nil || !moved {
		t.Fatalf("moved=%v err=%v", moved, err)
	}
	sameAfter, later := raise(at), raise(at.Add(time.Millisecond))
	long := strings.Repeat("x", 40<<10)
	linked, err := r.LinkChatReply("s1", 7, mark, long)
	if err != nil || linked != 1 {
		t.Fatalf("linked=%d err=%v, want only the question waiting on the person when the reply was sent", linked, err)
	}
	var id, message string
	if err := r.read.QueryRow(`SELECT ask_id,message FROM ask_chat_replies`).Scan(&id, &message); err != nil {
		t.Fatal(err)
	}
	if id != sameBefore.ID || id == sameAfter.ID || id == withALead.ID || id == later.ID || message != long {
		t.Fatalf("linked %s with a %d byte message", id, len(message))
	}
}

func TestAReplyTheTransportOnlyAcceptedAnswersNothingUntilDelivered(t *testing.T) {
	r := openTestRegistry(t)
	if err := r.RecordObservedSession(surface.Session{ID: "s1", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI}); err != nil {
		t.Fatal(err)
	}
	asked := time.Now().Add(-time.Second)
	ask, err := r.RaiseAsk(Ask{SessionID: "s1", Origin: AskOriginAgent, Title: "Ship?", RoutedTo: AskToPerson, Questions: []AskQuestion{{Question: "Ship?", Options: []AskOption{{ID: "o0", Label: "Yes"}}}}}, asked)
	if err != nil {
		t.Fatal(err)
	}
	intent, err := r.RecordDeliveryIntent(DeliveryIntentInput{SenderSessionID: surface.PersonSessionID, TargetSessionID: "s1", Message: "Skip it", Status: DeliveryIntentSubmitted, Evidence: surface.EvidenceSubmitted})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := r.MarkDeliveryIntentSent(intent.ID, "msg-1", surface.EvidenceTransportAccepted); err != nil {
		t.Fatal(err)
	}
	if _, err := r.LinkChatReply("s1", intent.ID, mustMark(t, r), "Skip it"); err != nil {
		t.Fatal(err)
	}
	if answered, err := r.AnswerAsksInChat(time.Now()); err != nil || len(answered) != 0 {
		t.Fatalf("a reply only the transport took answered %v err=%v", answered, err)
	}
	if _, err := r.ReconcileDeliveryIntent("s1", "msg-1"); err != nil {
		t.Fatal(err)
	}
	answered, err := r.AnswerAsksInChat(time.Now())
	if err != nil || len(answered) != 1 || answered[0].Ask.ID != ask.ID || answered[0].MessageID != intent.UUID {
		t.Fatalf("the delivered reply answered %+v err=%v", answered, err)
	}
}

func mustMark(t *testing.T, r *Registry) ChatReplyMark {
	t.Helper()
	mark, err := r.MarkChatReply("s1")
	if err != nil {
		t.Fatal(err)
	}
	return mark
}
