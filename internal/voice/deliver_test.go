package voice

import (
	"errors"
	"fmt"
	"reflect"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/testkit"
)

func sessionTarget() *targetFixture {
	return &targetFixture{session: surface.Session{ID: "target-a", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Name: "Fieldnotes build", Transport: "desktop"}}
}

type replay struct{ next int64 }

func (r *replay) event(method string, params map[string]any) Event {
	r.next++
	return Event{Sequence: r.next, Method: method, Params: params}
}

func (r *replay) said(role, text string) []Event {
	words := strings.Fields(text)
	events := make([]Event, 0, len(words)+1)
	for i, word := range words {
		if i > 0 {
			word = " " + word
		}
		events = append(events, r.event("thread/realtime/transcript/delta", map[string]any{"role": role, "delta": word}))
	}
	return append(events, r.event("thread/realtime/transcript/done", map[string]any{"role": role, "text": text}))
}

func (r *replay) delegated() Event {
	r.next++
	return delegation(r.next)
}

func keptTexts(events []Event) []string {
	var texts []string
	for _, event := range events {
		if event.Method == "voice/utterance/kept" {
			texts = append(texts, event.Params["text"].(string))
		}
	}
	return texts
}

func TestAReplayedCallKeepsThanksAndDeliversRequestsVerbatimAndWhole(t *testing.T) {
	target := sessionTarget()
	f := newFixture(t, fixtureOptions{target: target})
	var mu sync.Mutex
	var logged []string
	f.service.SetLog(func(format string, args ...any) {
		mu.Lock()
		defer mu.Unlock()
		logged = append(logged, fmt.Sprintf(format, args...))
	})
	selectAndConnect(t, f, target)
	r := &replay{next: 100}

	f.observe(r.said("user", "Perfect, thank you.")...)
	f.observe(r.said("assistant", "You're welcome.")...)
	f.observe(r.said("user", "Run the tests again.")...)
	f.observe(r.said("assistant", "Sending that to the session.")...)
	f.observe(r.delegated())
	testkit.Eventually(t, "the request to reach the session", 5*time.Second, func() bool { return len(target.sends()) == 1 })

	// The model asks what to fix: the first half is still open.
	f.observe(r.said("user", "Can you")...)
	f.observe(r.said("assistant", "Sure, what should I fix?")...)
	f.observe(r.said("user", "fix the failing tests")...)
	f.observe(r.delegated(), r.delegated())
	testkit.Eventually(t, "the split request to reach the session", 5*time.Second, func() bool { return len(target.sends()) == 2 })

	// A pause with no answer leaves the first half open too.
	f.observe(r.said("user", "and then push")...)
	f.observe(r.said("user", "the branch")...)
	f.observe(r.delegated())
	testkit.Eventually(t, "the unanswered split request to reach the session", 5*time.Second, func() bool { return len(target.sends()) == 3 })

	// The delegation can come before its utterance's transcript is done.
	f.observe(r.event("thread/realtime/transcript/delta", map[string]any{"role": "user", "delta": "Open the"}))
	f.observe(r.delegated())
	f.observe(r.event("thread/realtime/transcript/done", map[string]any{"role": "user", "text": "Open the pull request"}))
	testkit.Eventually(t, "the early-delegated request to reach the session", 5*time.Second, func() bool { return len(target.sends()) == 4 })

	f.observe(r.said("assistant", "Done, it's open.")...)
	f.observe(r.said("user", "Great.")...)
	f.observe(r.said("assistant", "Glad to help.")...)
	hangUp(t, f)
	f.service.Close()

	want := []string{"Run the tests again.", "Can you\nfix the failing tests", "and then push\nthe branch", "Open the pull request"}
	if sends := target.sends(); !reflect.DeepEqual(sends, want) {
		t.Fatalf("sends=%q\nwant %q", sends, want)
	}
	if kept := keptTexts(f.events()); !reflect.DeepEqual(kept, []string{"Perfect, thank you.", "Great."}) {
		t.Fatalf("kept=%q", kept)
	}
	if !hasEventWith(f.events(), "voice/utterance/kept", "messageId", "voice-transcript:104") || !hasEventWith(f.events(), "voice/utterance/kept", "targetId", "target-a") {
		t.Fatalf("kept events do not name the transcript and the session: %+v", f.events())
	}
	mu.Lock()
	defer mu.Unlock()
	if len(logged) != 2 || logged[0] != `voice: kept "Perfect, thank you." with voice instead of sending it to Fieldnotes build (target-a, voice-transcript:104)` {
		t.Fatalf("logged=%q", logged)
	}
}

func TestAKeptUtteranceIsSentOnOnceByThePerson(t *testing.T) {
	target := sessionTarget()
	f := targetSelected(t, target)
	f.observe(Event{Sequence: 1, Method: "thread/realtime/transcript/done", Params: map[string]any{"role": "user", "text": "Looks good to me"}})
	f.observe(Event{Sequence: 2, Method: "thread/realtime/transcript/done", Params: map[string]any{"role": "assistant", "text": "Great."}})
	f.observe(Event{Sequence: 3, Method: "thread/realtime/transcript/delta", Params: map[string]any{"role": "user", "delta": "And"}})
	if !hasEventWith(f.events(), "voice/utterance/kept", "messageId", "voice-transcript:1") {
		t.Fatalf("the answered utterance was not kept: %+v", f.events())
	}
	muteCall(t, f, true, 1)
	apply(t, f, Action{Action: "send-kept", AttemptID: "call-a", MessageID: "voice-transcript:1"})
	if !hasEventWith(f.events(), "voice/delegation/dispatched", "messageId", "voice-transcript:1") {
		t.Fatalf("sending on was not recorded: %+v", f.events())
	}
	if _, err := f.Apply(Action{Action: "send-kept", AttemptID: "call-a", MessageID: "voice-transcript:1"}); err == nil {
		t.Fatal("a kept utterance was sent on twice")
	}
	if _, err := f.Apply(Action{Action: "send-kept", AttemptID: "call-a", MessageID: "voice-transcript:3"}); err == nil {
		t.Fatal("an utterance voice never kept was sent on")
	}
	f.service.Close()
	if sends := target.sends(); !reflect.DeepEqual(sends, []string{"Looks good to me"}) {
		t.Fatalf("sends=%q", sends)
	}
}

func TestAKeptUtteranceIsSentOnOnlyToTheSessionItWasSaidTo(t *testing.T) {
	target := sessionTarget()
	f := targetSelected(t, target)
	f.observe(Event{Sequence: 1, Method: "thread/realtime/transcript/done", Params: map[string]any{"role": "user", "text": "Looks good to me"}})
	f.observe(Event{Sequence: 2, Method: "thread/realtime/transcript/done", Params: map[string]any{"role": "assistant", "text": "Great."}})
	f.observe(Event{Sequence: 3, Method: "thread/realtime/transcript/delta", Params: map[string]any{"role": "user", "delta": "And"}})
	f.service.mu.Lock()
	said := *f.service.state.State.Target
	f.service.state.State.Target = &surface.Session{ID: "target-b", Surface: surface.KindCodex, Name: "Docs"}
	f.service.unlock()
	if _, err := f.Apply(Action{Action: "send-kept", AttemptID: "call-a", MessageID: "voice-transcript:1"}); err == nil || !strings.Contains(err.Error(), "moved to another session") {
		t.Fatalf("a kept utterance was sent on to a session it was not said to: %v", err)
	}
	f.service.mu.Lock()
	f.service.state.State.Target = &said
	f.service.unlock()
	apply(t, f, Action{Action: "send-kept", AttemptID: "call-a", MessageID: "voice-transcript:1"})
	f.service.Close()
	if sends := target.sends(); !reflect.DeepEqual(sends, []string{"Looks good to me"}) {
		t.Fatalf("sends=%q", sends)
	}
}

func TestAnUndeliveredUtteranceIsKeptWhenTheCallMovesAway(t *testing.T) {
	target := sessionTarget()
	f := targetSelected(t, target)
	f.observe(Event{Sequence: 1, Method: "thread/realtime/transcript/done", Params: map[string]any{"role": "user", "text": "Hold on a second"}})
	apply(t, f, Action{Action: "transfer", TargetID: ""})
	f.observe(Event{Sequence: 2, Method: "thread/realtime/transcript/done", Params: map[string]any{"role": "user", "text": "What's running?"}}, delegation(3))
	f.service.Close()
	if kept := keptTexts(f.events()); !reflect.DeepEqual(kept, []string{"Hold on a second"}) {
		t.Fatalf("kept=%q", kept)
	}
	if sends := target.sends(); len(sends) != 0 {
		t.Fatalf("an orchestrator call delivered to the session: %q", sends)
	}
}

func operatorNotes(p *fixtureProvider) []string {
	p.mu.Lock()
	defer p.mu.Unlock()
	var notes []string
	for i, method := range p.requests {
		if method != "thread/inject_items" {
			continue
		}
		item := p.params[i]["items"].([]map[string]any)[0]
		notes = append(notes, item["content"].([]map[string]any)[0]["text"].(string))
	}
	return notes
}

func TestTheOperatorIsGivenTheDeliverRuleWheneverACallIsBoundToASession(t *testing.T) {
	target := sessionTarget()
	f := newFixture(t, fixtureOptions{target: target})
	connectFixture(t, f)
	if notes := operatorNotes(f.provider); len(notes) != 0 {
		t.Fatalf("an orchestrator call told the operator %q", notes)
	}
	apply(t, f, Action{Action: "transfer", TargetID: "target-a"})
	apply(t, f, Action{Action: "transfer", TargetID: ""})
	if notes := operatorNotes(f.provider); !reflect.DeepEqual(notes, []string{operatorDeliver}) {
		t.Fatalf("notes=%q", notes)
	}
	hangUp(t, f)

	bound := targetSelected(t, sessionTarget())
	if notes := operatorNotes(bound.provider); !reflect.DeepEqual(notes, []string{operatorDeliver}) {
		t.Fatalf("a session-bound call told the operator %q", notes)
	}
}

func TestASessionBoundCallDoesNotStartWithoutTheOperatorsRule(t *testing.T) {
	target := sessionTarget()
	f := newFixture(t, fixtureOptions{target: target})
	apply(t, f, Action{Action: "prepare"})
	apply(t, f, Action{Action: "select", TargetID: target.session.ID})
	f.provider.mu.Lock()
	f.provider.failMethod = map[string]error{"thread/inject_items": errors.New("operator busy")}
	f.provider.mu.Unlock()
	if _, err := f.Apply(Action{Action: "start", AttemptID: "call-a", SDP: "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\n"}); err == nil {
		t.Fatal("a session-bound call started without the operator's rule")
	}
	if requests, _, _ := f.provider.snapshot(); slices.Contains(requests, "thread/realtime/start") {
		t.Fatalf("requests=%q", requests)
	}
	f.provider.mu.Lock()
	f.provider.failMethod = nil
	f.provider.mu.Unlock()
	connectFixture(t, f)
	apply(t, f, Action{Action: "transfer", TargetID: ""})
	f.provider.mu.Lock()
	f.provider.failMethod = map[string]error{"thread/inject_items": errors.New("operator busy")}
	f.provider.mu.Unlock()
	if _, err := f.Apply(Action{Action: "transfer", TargetID: "target-a"}); err == nil {
		t.Fatal("a call moved to a session without the operator's rule")
	}
	if got := f.View().Target; got != nil {
		t.Fatalf("target=%+v", got)
	}
}

func TestAReplyAnswersOnlyWhatWasSaidBeforeItBegan(t *testing.T) {
	target := sessionTarget()
	f := targetSelected(t, target)
	r := &replay{}
	f.observe(r.said("user", "Thanks for that.")...)
	f.observe(r.event("thread/realtime/transcript/delta", map[string]any{"role": "assistant", "delta": "You're"}))
	f.observe(r.said("user", "Now rerun the build")...)
	f.observe(r.event("thread/realtime/transcript/done", map[string]any{"role": "assistant", "text": "You're welcome."}))
	f.observe(r.said("user", "and the linter")...)
	f.observe(r.delegated())
	testkit.Eventually(t, "the request to reach the session", 5*time.Second, func() bool { return len(target.sends()) == 1 })
	f.service.Close()
	if kept := keptTexts(f.events()); !reflect.DeepEqual(kept, []string{"Thanks for that."}) {
		t.Fatalf("kept=%q", kept)
	}
	if sends := target.sends(); !reflect.DeepEqual(sends, []string{"Now rerun the build\nand the linter"}) {
		t.Fatalf("sends=%q", sends)
	}
}

func TestADeliveryArmedForAMutedOrEmptyUtteranceDoesNotCarryOver(t *testing.T) {
	target := sessionTarget()
	f := targetSelected(t, target)
	f.observe(Event{Sequence: 1, Method: "thread/realtime/transcript/delta", Params: map[string]any{"role": "user", "delta": "um"}}, delegation(2))
	f.observe(Event{Sequence: 3, Method: "thread/realtime/transcript/done", Params: map[string]any{"role": "user", "text": " "}})
	f.observe(Event{Sequence: 4, Method: "thread/realtime/transcript/delta", Params: map[string]any{"role": "user", "delta": "Push"}}, delegation(5))
	muteCall(t, f, true, 1)
	f.observe(Event{Sequence: 6, Method: "thread/realtime/transcript/done", Params: map[string]any{"role": "user", "text": "Push it"}})
	muteCall(t, f, false, 2)
	f.observe(Event{Sequence: 7, Method: "thread/realtime/transcript/done", Params: map[string]any{"role": "user", "text": "Cool."}})
	f.service.Close()
	if sends := target.sends(); len(sends) != 0 {
		t.Fatalf("an armed delivery carried over: %q", sends)
	}
}

func TestAKeptUtteranceSentAsTheCallEndsIsNotShownUnsent(t *testing.T) {
	target := sessionTarget()
	f := newFixture(t, fixtureOptions{target: target})
	selectAndConnect(t, f, target)
	f.observe(Event{Sequence: 1, Method: "thread/realtime/transcript/done", Params: map[string]any{"role": "user", "text": "Nice work"}})
	f.observe(Event{Sequence: 2, Method: "thread/realtime/transcript/done", Params: map[string]any{"role": "assistant", "text": "Thanks."}})
	f.observe(Event{Sequence: 3, Method: "thread/realtime/transcript/delta", Params: map[string]any{"role": "user", "delta": "Ok"}})
	f.gate.hold("Sent")
	sent := make(chan error, 1)
	go func() {
		_, err := f.Apply(Action{Action: "send-kept", AttemptID: "call-a", MessageID: "voice-transcript:1"})
		sent <- err
	}()
	f.gate.reached(t, "Sent")
	apply(t, f, Action{Action: "stop", AttemptID: "call-a"})
	f.gate.release("Sent")
	if err := <-sent; err == nil {
		t.Fatal("a send that outlived its call reported a followed reply")
	}
	if !hasEventWith(f.events(), "voice/delegation/dispatched", "messageId", "voice-transcript:1") {
		t.Fatalf("the sent utterance has no outcome: %+v", f.events())
	}
}

func TestOnlyADeliverDelegationReachesTheSession(t *testing.T) {
	target := sessionTarget()
	f := targetSelected(t, target)
	other := func(sequence int64, input string) Event {
		return Event{Sequence: sequence, Method: "thread/realtime/itemAdded", Params: map[string]any{"item": map[string]any{"type": "handoff_request", "input_transcript": input}}}
	}
	f.observe(Event{Sequence: 1, Method: "thread/realtime/transcript/done", Params: map[string]any{"role": "user", "text": "Take me back to the orchestrator"}}, other(2, "The person wants to return to the orchestrator."))
	f.observe(Event{Sequence: 3, Method: "thread/realtime/transcript/done", Params: map[string]any{"role": "assistant", "text": "Switching you over."}})
	f.observe(Event{Sequence: 4, Method: "thread/realtime/transcript/done", Params: map[string]any{"role": "user", "text": "Run the tests"}}, other(5, " Deliver. "))
	testkit.Eventually(t, "the delivered request", 5*time.Second, func() bool { return len(target.sends()) == 1 })
	f.service.Close()
	if sends := target.sends(); !reflect.DeepEqual(sends, []string{"Run the tests"}) {
		t.Fatalf("sends=%q", sends)
	}
	if kept := keptTexts(f.events()); !reflect.DeepEqual(kept, []string{"Take me back to the orchestrator"}) {
		t.Fatalf("kept=%q", kept)
	}
	if !hasEventWith(f.events(), "voice/delegation/not-deliver", "input", "The person wants to return to the orchestrator.") {
		t.Fatalf("a delegation that was not deliver went unrecorded: %+v", f.events())
	}
}

// Codex steers a delegation that arrives during a running operator turn into
// that turn, where the daemon's tool gate cannot see it; the event is what
// still counts it.
func TestADelegationSteeredIntoARunningTurnIsStillRecordedWhenNotDeliver(t *testing.T) {
	target := sessionTarget()
	f := targetSelected(t, target)
	f.observe(Event{Sequence: 1, Method: "turn/started", Params: map[string]any{"threadId": "operator", "turn": map[string]any{"id": "worker-start", "status": "inProgress"}}})
	f.observe(Event{Sequence: 2, Method: "thread/realtime/transcript/done", Params: map[string]any{"role": "user", "text": "Run the tests again"}}, Event{Sequence: 3, Method: "thread/realtime/itemAdded", Params: map[string]any{"item": map[string]any{"type": "handoff_request", "input_transcript": "Run the tests again."}}})
	testkit.Eventually(t, "the delegation to be recorded", 5*time.Second, func() bool {
		return hasEventWith(f.events(), "voice/delegation/not-deliver", "input", "Run the tests again.")
	})
	f.service.Close()
	if sends := target.sends(); len(sends) != 0 {
		t.Fatalf("a delegation that was not deliver reached the session: %q", sends)
	}
	if !hasEventWith(f.events(), "voice/delegation/not-deliver", "targetId", "target-a") {
		t.Fatalf("the recorded delegation did not name the session the call is with: %+v", f.events())
	}
}

func TestADeliveryQueuedBeforeTheCallMovesIsKeptNotSentElsewhere(t *testing.T) {
	target := sessionTarget()
	f := targetSelected(t, target)
	f.gate.hold("thread/realtime/appendText")
	moved := make(chan error, 1)
	go func() {
		_, err := f.Apply(Action{Action: "transfer", TargetID: ""})
		moved <- err
	}()
	f.gate.reached(t, "thread/realtime/appendText")
	f.observe(Event{Sequence: 1, Method: "thread/realtime/transcript/done", Params: map[string]any{"role": "user", "text": "Run the tests"}}, delegation(2))
	f.gate.release("thread/realtime/appendText")
	if err := <-moved; err != nil {
		t.Fatal(err)
	}
	testkit.Eventually(t, "the queued request to be kept", 5*time.Second, func() bool { return len(keptTexts(f.events())) == 1 })
	f.service.Close()
	if kept := keptTexts(f.events()); !reflect.DeepEqual(kept, []string{"Run the tests"}) || !hasEventWith(f.events(), "voice/utterance/kept", "targetId", "target-a") {
		t.Fatalf("kept=%q events=%+v", kept, f.events())
	}
	if sends := target.sends(); len(sends) != 0 {
		t.Fatalf("a request said to the session was sent after the call moved: %q", sends)
	}
}
