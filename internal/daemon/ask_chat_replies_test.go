package daemon

import (
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func raiseTestAsk(t *testing.T, r *registry.Registry, sessionID, origin, routedTo string) registry.Ask {
	t.Helper()
	ask, err := r.RaiseAsk(registry.Ask{SessionID: sessionID, Origin: origin, Title: "Ship it?", RoutedTo: routedTo,
		Questions: []registry.AskQuestion{{Question: "Ship it?", Options: []registry.AskOption{{ID: "o0", Label: "Yes"}}}, {Question: "Today?", Options: []registry.AskOption{{ID: "o0", Label: "Yes"}}}}}, time.Now())
	if err != nil {
		t.Fatal(err)
	}
	return ask
}

func busy(t *testing.T, r *registry.Registry, fake *daemonSurface, session *surface.Session) {
	t.Helper()
	session.Status = surface.StatusBusy
	if err := r.RecordObservedSession(*session); err != nil {
		t.Fatal(err)
	}
	fake.sessions[session.ID] = *session
	fake.observations[session.ID] = &surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "turn"}
	fake.rejectBusy = true
	if !fake.caps.Steer {
		fake.caps = surface.Capabilities{Send: true}
	}
}

func idle(t *testing.T, r *registry.Registry, fake *daemonSurface, session *surface.Session) {
	t.Helper()
	session.Status = surface.StatusIdle
	if err := r.RecordObservedSession(*session); err != nil {
		t.Fatal(err)
	}
	fake.sessions[session.ID] = *session
	fake.observations[session.ID] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "turn"}
}

func personSends(t *testing.T, d *Daemon, p principal, action, sessionID, message string) actionReply {
	t.Helper()
	body, err := json.Marshal(map[string]any{"action": action, "sessionId": sessionID, "message": message, "author": surface.AuthorPerson})
	if err != nil {
		t.Fatal(err)
	}
	reply := d.performAction(t.Context(), p, actionFormatAPIv1, body, "")
	if reply.Status != http.StatusOK {
		t.Fatalf("%s: status=%d body=%s", action, reply.Status, reply.Body)
	}
	return reply
}

func TestThePersonsChatMessageAnswersTheSessionsOpenAsk(t *testing.T) {
	d, r, fake, _, to := daemonFixture(t)
	answered := raiseTestAsk(t, r, to.ID, registry.AskOriginAgent, registry.AskToPerson)
	permission := raiseTestAsk(t, r, to.ID, registry.AskOriginPermission, registry.AskToPerson)
	withALead := raiseTestAsk(t, r, to.ID, registry.AskOriginAgent, "from")
	elsewhere := raiseTestAsk(t, r, "from", registry.AskOriginAgent, registry.AskToPerson)
	reply := "Go with the second one. " + strings.Repeat("x", 40<<10)
	personSends(t, d, inboxPerson, "send", to.ID, reply)
	if len(fake.sent) != 1 || fake.sent[0] != reply {
		t.Fatalf("the reply reached the agent as %q", fake.sent)
	}
	got, _, err := r.Ask(answered.ID)
	if err != nil {
		t.Fatal(err)
	}
	if got.State != registry.AskAnswered || got.AnsweredVia != registry.AskAnsweredInChat || got.AnsweredBy != registry.AskToPerson || got.AppliedAt.IsZero() || got.ApplyID == "" {
		t.Fatalf("answered ask = %+v", got)
	}
	if got.Answer.Note != reply {
		t.Fatalf("the answer recorded a %d byte note", len(got.Answer.Note))
	}
	for name, id := range map[string]string{"a permission ask": permission.ID, "an ask still with a lead": withALead.ID, "another session's ask": elsewhere.ID} {
		if state := stateOfAsk(t, r, id); state != registry.AskOpen {
			t.Fatalf("%s was closed by the chat message: %s", name, state)
		}
	}
	history, err := r.ListHistory(100, to.ID)
	if err != nil {
		t.Fatal(err)
	}
	recorded := false
	for _, entry := range history {
		recorded = recorded || entry.Kind == "request-answered" && entry.Message == answered.ID && entry.Result == "answered in chat by message "+got.ApplyID
	}
	if !recorded {
		t.Fatalf("no answered-in-chat history for %s: %+v", answered.ID, history)
	}
}

func TestASteerFromThePersonAnswersTheOpenAsk(t *testing.T) {
	d, r, fake, _, to := daemonFixture(t)
	busy(t, r, fake, &to)
	fake.caps = surface.Capabilities{Send: true, Steer: true}
	ask := raiseTestAsk(t, r, to.ID, registry.AskOriginAgent, registry.AskToPerson)
	personSends(t, d, inboxPerson, "steer", to.ID, "Skip it")
	if len(fake.steered) != 1 {
		t.Fatalf("steered=%v sent=%v", fake.steered, fake.sent)
	}
	if state := stateOfAsk(t, r, ask.ID); state != registry.AskAnswered {
		t.Fatalf("a steered reply left the ask %s", state)
	}
}

func TestOnlyThePersonsMessageAnswersAnAsk(t *testing.T) {
	d, r, fake, from, to := daemonFixture(t)
	ask := raiseTestAsk(t, r, to.ID, registry.AskOriginAgent, registry.AskToPerson)
	sends := map[string]struct {
		p    principal
		body map[string]any
	}{
		"a send with no author":         {inboxPerson, map[string]any{"action": "send", "sessionId": to.ID, "message": "no author"}},
		"another session's send":        {inboxPerson, map[string]any{"action": "send", "sessionId": to.ID, "message": "from a peer", "sourceSessionId": from.ID}},
		"a session naming the person":   {sessionPrincipal(from.ID), map[string]any{"action": "send", "sessionId": to.ID, "message": "posing", "author": surface.AuthorPerson}},
		"a paired host's session agent": {principal{Kind: principalHost, HostName: "laptop", Claimed: "session " + from.ID}, map[string]any{"action": "send", "sessionId": to.ID, "message": "posing", "author": surface.AuthorPerson}},
	}
	for name, send := range sends {
		body, err := json.Marshal(send.body)
		if err != nil {
			t.Fatal(err)
		}
		d.performAction(t.Context(), send.p, actionFormatAPIv1, body, "")
		if state := stateOfAsk(t, r, ask.ID); state != registry.AskOpen {
			t.Fatalf("%s closed the ask: %s", name, state)
		}
	}
	if len(fake.sent) == 0 {
		t.Fatal("no send was delivered, so the test proves nothing")
	}
}

func TestAQueuedReplyAnswersTheAskOnlyOnceDelivered(t *testing.T) {
	d, r, fake, _, to := daemonFixture(t)
	busy(t, r, fake, &to)
	ask := raiseTestAsk(t, r, to.ID, registry.AskOriginAgent, registry.AskToPerson)
	reply := personSends(t, d, inboxPerson, "send", to.ID, "Later is fine")
	if !strings.Contains(string(reply.Body), `"queued"`) || len(fake.sent) != 0 {
		t.Fatalf("the reply was not queued: sent=%v body=%s", fake.sent, reply.Body)
	}
	d.answerAsksInChat()
	if state := stateOfAsk(t, r, ask.ID); state != registry.AskOpen {
		t.Fatalf("a queued reply closed the ask before delivery: %s", state)
	}
	later := raiseTestAsk(t, r, to.ID, registry.AskOriginAgent, registry.AskToPerson)
	idle(t, r, fake, &to)
	d.drainMessageQueue(t.Context(), fake, &to)
	if len(fake.sent) != 1 {
		t.Fatalf("the queued reply was not delivered: %v", fake.sent)
	}
	if state := stateOfAsk(t, r, ask.ID); state != registry.AskAnswered {
		t.Fatalf("the delivered reply left the ask %s", state)
	}
	if state := stateOfAsk(t, r, later.ID); state != registry.AskOpen {
		t.Fatalf("a reply sent before a question was asked answered it: %s", state)
	}
}

func TestACancelledQueuedReplyLeavesTheAskOpen(t *testing.T) {
	for _, end := range []string{"cancelled", "dead-lettered"} {
		t.Run(end, func(t *testing.T) {
			d, r, fake, _, to := daemonFixture(t)
			busy(t, r, fake, &to)
			ask := raiseTestAsk(t, r, to.ID, registry.AskOriginAgent, registry.AskToPerson)
			personSends(t, d, inboxPerson, "send", to.ID, "Never mind")
			rows, err := r.ListQueue(false, nil)
			if err != nil || len(rows) != 1 {
				t.Fatalf("queue=%+v err=%v", rows, err)
			}
			if end == "cancelled" {
				_, err = r.CancelMessage(rows[0].ID)
			} else {
				if _, err = r.ClaimNextMessage(to.ID, time.Now()); err == nil {
					err = r.DeadLetterMessage(rows[0].ID, errors.New("gave up"))
				}
			}
			if err != nil {
				t.Fatal(err)
			}
			d.answerAsksInChat()
			if state := stateOfAsk(t, r, ask.ID); state != registry.AskOpen {
				t.Fatalf("a %s reply closed the ask: %s", end, state)
			}
			personSends(t, d, inboxPerson, "send", to.ID, "Second try")
			idle(t, r, fake, &to)
			d.drainMessageQueue(t.Context(), fake, &to)
			if state := stateOfAsk(t, r, ask.ID); state != registry.AskAnswered {
				t.Fatalf("a later delivered reply left the ask %s", state)
			}
		})
	}
}

func TestAnAgentDismissesAQuestionWithANote(t *testing.T) {
	f := newMCPWriteFixture(t)
	if err := f.r.SetAlias("kat", "from"); err != nil {
		t.Fatal(err)
	}
	ask := raiseTestAsk(t, f.r, "to", registry.AskOriginAgent, registry.AskToPerson)
	if out, refused := callMCP(t, f.parent, "agenthail_answer", map[string]any{"requestId": ask.ID, "decision": "dismiss", "message": "He picked the second one", "clientRequestId": "d1"}); refused {
		t.Fatalf("dismiss refused: %v", out)
	}
	if state := stateOfAsk(t, f.r, ask.ID); state != registry.AskWithdrawn {
		t.Fatalf("the dismissed question is %s", state)
	}
	if notes := notesTo(t, f.r, "to", `@kat closed your question "Ship it?": He picked the second one`); len(notes) != 1 {
		t.Fatalf("the asker was told %v", notesTo(t, f.r, "to", "your question"))
	}
	if code := refusalCode(t, f.parent, "agenthail_answer", map[string]any{"requestId": "turn:to", "sessionId": "to", "decision": "dismiss", "clientRequestId": "d2"}); code != "forbidden" {
		t.Fatalf("an agent dismissing a wait got %q", code)
	}
}

func deadDeliveryAsk(t *testing.T, r *registry.Registry, sender string) registry.Ask {
	t.Helper()
	if _, _, err := r.QueueDeliveryWithIntent("to", "maybe lost", "", surface.SendOptions{SourceSessionID: sender}); err != nil {
		t.Fatal(err)
	}
	item, err := r.ClaimNextMessage("to", time.Now())
	if err != nil || item == nil {
		t.Fatalf("item=%+v err=%v", item, err)
	}
	if err := r.DeadLetterUnknown(item.ID, errors.New("connection closed")); err != nil {
		t.Fatal(err)
	}
	if err := r.SyncDeliveryAsks(time.Now()); err != nil {
		t.Fatal(err)
	}
	asks := openDeliveryAsks(t, r)
	if len(asks) != 1 || asks[0].RoutedTo != sender || !slices.Contains(optionIDs(asks[0]), registry.DeliveryDismiss) {
		t.Fatalf("asks=%+v, want one delivery question for %s offering dismiss", asks, sender)
	}
	return asks[0]
}

func TestAnAgentPicksADeliveryQuestionsOwnDismiss(t *testing.T) {
	f := newMCPWriteFixture(t)
	ask := deadDeliveryAsk(t, f.r, "from")
	if out, refused := callMCP(t, f.parent, "agenthail_answer", map[string]any{"requestId": ask.ID, "sessionId": "from", "decision": "dismiss", "clientRequestId": "d1"}); refused {
		t.Fatalf("picking the question's own dismiss was refused: %v", out)
	}
	if state := stateOfAsk(t, f.r, ask.ID); state != registry.AskAnswered {
		t.Fatalf("the delivery question is %s, want it answered with its dismiss option", state)
	}
}

func TestOnlyTheSessionADeliveryQuestionIsForDismissesItFromAPairedHost(t *testing.T) {
	for name, c := range map[string]struct {
		p    principal
		want int
	}{
		"its sender":                {sessionPrincipal("from"), http.StatusOK},
		"its sender on a host":      {principal{Kind: principalHost, HostName: "laptop", Claimed: "session from"}, http.StatusOK},
		"another session":           {sessionPrincipal("to"), http.StatusForbidden},
		"another session on a host": {principal{Kind: principalHost, HostName: "laptop", Claimed: "session to"}, http.StatusForbidden},
	} {
		t.Run(name, func(t *testing.T) {
			d, r, _, _, _ := daemonFixture(t)
			ask := deadDeliveryAsk(t, r, "from")
			reply := dismiss(t, d, c.p, dashboardActionRequest{SessionID: "from", RequestID: ask.ID})
			if reply.Status != c.want {
				t.Fatalf("status=%d body=%s, want %d", reply.Status, reply.Body, c.want)
			}
			want := registry.AskOpen
			if c.want == http.StatusOK {
				want = registry.AskAnswered
			}
			if state := stateOfAsk(t, r, ask.ID); state != want {
				t.Fatalf("the delivery question is %s, want %s", state, want)
			}
		})
	}
}

func TestAPairedHostsDismissalKeepsTheCallersScope(t *testing.T) {
	local, remote, record := pairedFederation(t)
	asked, err := remote.reg.Session("remote-a")
	if err != nil {
		t.Fatal(err)
	}
	project := remote.daemon.resolveProject(*asked)
	raise := func() registry.Ask {
		ask, err := remote.reg.RaiseAsk(registry.Ask{SessionID: "remote-a", Origin: registry.AskOriginAgent, Title: "Deploy it now?", RoutedTo: registry.AskToPerson,
			Questions: []registry.AskQuestion{{Question: "Deploy it now?", Options: []registry.AskOption{{ID: "o0", Label: "Deploy"}}}}}, time.Now())
		if err != nil {
			t.Fatal(err)
		}
		return ask
	}
	dismissFrom := func(ask registry.Ask, scope string) *httptest.ResponseRecorder {
		return local.request(t, http.MethodPost, "/api/v1/actions", map[string]string{"action": dismissDecisionAction, "sessionId": hosts.Qualify(record.ID, "remote-a"), "requestId": ask.ID, "sourceSessionId": "local-a", "scopeProjectId": scope})
	}
	refused := raise()
	if response := dismissFrom(refused, project+"-elsewhere"); response.Code != http.StatusForbidden || !strings.Contains(response.Body.String(), "out_of_scope") {
		t.Fatalf("a dismissal from another project: status=%d body=%s", response.Code, response.Body)
	}
	if state := stateOfAsk(t, remote.reg, refused.ID); state != registry.AskOpen {
		t.Fatalf("a refused dismissal left the question %s", state)
	}
	allowed := raise()
	if response := dismissFrom(allowed, project); response.Code != http.StatusOK {
		t.Fatalf("a dismissal in the caller's project: status=%d body=%s", response.Code, response.Body)
	}
	if state := stateOfAsk(t, remote.reg, allowed.ID); state != registry.AskWithdrawn {
		t.Fatalf("the dismissed question is %s", state)
	}
}
