package voice

import (
	"context"
	"errors"
	"slices"
	"strconv"
	"strings"
	"unicode"

	"github.com/zm2231/agenthail/internal/surface"
)

// errInputMuted answers a voice tool that would act while the phone's
// microphone is muted: speech the person did not mean to send must not act.
// Reading tools stay available.
var errInputMuted = errors.New("Microphone input is muted. No voice-requested action was taken; unmute or use the call controls.")

var errSpokenWhileMuted = errors.New("microphone input was muted; the request was not sent")

// refuseMuted returns errInputMuted while the call's input is muted. Actions
// taken by voice check it again just before their irreversible I/O, since a
// mute can arrive while they are planned. The caller holds no lock.
func (s *Service) refuseMuted() error {
	s.mu.Lock()
	muted := s.state.State.InputMuted
	s.unlock()
	if muted {
		return errInputMuted
	}
	return nil
}

type spokenRequest struct {
	attemptID, messageID, text string
	// target and utterances are whom it was said to and what was said, so a
	// request whose call moved first is kept rather than sent elsewhere.
	target     surface.Session
	utterances []utterance
}

// utterance is a finished user transcript on a session-bound call that has
// been neither delivered nor kept.
type utterance struct {
	messageID, text string
	// answered is set once the realtime model replied to it with something
	// other than a question.
	answered bool
}

// trackSpeech follows a session-bound call's speech. The realtime model
// decides what reaches the session: its delegation is the call's deliver,
// which sends the person's own words since the last delivery. An utterance
// stays open until the person starts the next one, so a request split over a
// pause, or one the model answered with a question, still goes whole; one the
// model answered otherwise is kept with voice. The caller holds s.mu.
func (s *Service) trackSpeech(e Event) {
	if s.state.State.Target == nil {
		return
	}
	role, _ := e.Params["role"].(string)
	switch {
	case e.Method == "thread/realtime/transcript/delta" && role == "user":
		s.keepAnswered()
	case e.Method == "thread/realtime/transcript/done" && role == "user":
		s.heardUtterance(e)
	case e.Method == "thread/realtime/transcript/delta" && role == "assistant":
		if s.answerFor == nil {
			s.answerFor = s.openIDs()
		}
	case e.Method == "thread/realtime/transcript/done" && role == "assistant":
		text, _ := e.Params["text"].(string)
		text = strings.TrimSpace(text)
		answered := text != "" && !strings.HasSuffix(text, "?") && !strings.HasSuffix(text, "？")
		// A reply answers only what was said before it began.
		covered := s.answerFor
		if covered == nil {
			covered = s.openIDs()
		}
		s.answerFor = nil
		for i := range s.open {
			if slices.Contains(covered, s.open[i].messageID) {
				s.open[i].answered = answered
			}
		}
	case e.Method == "thread/realtime/itemAdded":
		item, _ := e.Params["item"].(map[string]any)
		input, _ := item["input_transcript"].(string)
		if kind, _ := item["type"].(string); kind != "handoff_request" {
			return
		}
		if !isDeliver(input) {
			s.otherDelegation(input)
			return
		}
		switch {
		case len(s.open) > 0:
			s.deliverHeard()
		case s.listening:
			// The delegation came before the transcript of the utterance
			// it delivers.
			s.deliverNext = true
		}
	}
}

// The caller holds s.mu.
func (s *Service) heardUtterance(e Event) {
	text, _ := e.Params["text"].(string)
	text = strings.TrimSpace(text)
	messageID := "voice-transcript:" + strconv.FormatInt(e.Sequence, 10)
	if s.settled[messageID] || slices.ContainsFunc(s.open, func(u utterance) bool { return u.messageID == messageID }) {
		return
	}
	armed := s.deliverNext
	s.deliverNext = false
	if text == "" {
		return
	}
	if s.state.State.InputMuted {
		s.settle(messageID)
		s.holdSpoken(messageID, errSpokenWhileMuted)
		return
	}
	s.keepAnswered()
	s.open = append(s.open, utterance{messageID: messageID, text: text})
	if armed {
		s.deliverHeard()
	}
}

// The caller holds s.mu.
func (s *Service) openIDs() []string {
	ids := make([]string, 0, len(s.open))
	for _, u := range s.open {
		ids = append(ids, u.messageID)
	}
	return ids
}

// deliverHeard queues every open utterance for the session as one request,
// in the order spoken and in the person's words. The caller holds s.mu.
func (s *Service) deliverHeard() {
	texts := make([]string, len(s.open))
	for i, u := range s.open {
		texts[i] = u.text
		s.settle(u.messageID)
	}
	last := s.open[len(s.open)-1]
	s.spoken = append(s.spoken, spokenRequest{attemptID: s.state.State.AttemptID, messageID: last.messageID, text: strings.Join(texts, "\n"), target: *s.state.State.Target, utterances: s.open})
	s.open = nil
	if !s.delivering {
		s.delivering = s.spawn(s.deliverSpoken)
	}
}

// keepAnswered keeps the open utterances the model answered. The caller
// holds s.mu.
func (s *Service) keepAnswered() {
	still := s.open[:0]
	for _, u := range s.open {
		if u.answered {
			s.keepUtterance(u, s.state.State.Target)
		} else {
			still = append(still, u)
		}
	}
	s.open = still
}

// keepHeard keeps every open utterance, when the call ends or moves away from
// the session they were said to. The caller holds s.mu.
func (s *Service) keepHeard() {
	for _, u := range s.open {
		s.keepUtterance(u, s.state.State.Target)
	}
	s.open, s.deliverNext, s.answerFor = nil, false, nil
}

type keptUtterance struct {
	text, targetID string
}

// keepUtterance records an utterance voice kept instead of sending it, so the
// call shows it and the person can still send it on. The caller holds s.mu.
func (s *Service) keepUtterance(u utterance, target *surface.Session) {
	s.settle(u.messageID)
	if s.kept == nil {
		s.kept = map[string]keptUtterance{}
	}
	params := map[string]any{"messageId": u.messageID, "text": u.text}
	if target != nil {
		params["targetId"] = target.ID
		s.kept[u.messageID] = keptUtterance{text: u.text, targetID: target.ID}
	}
	s.appendEvent(Event{Method: "voice/utterance/kept", Params: params})
	if logf, target := s.logf, target; logf != nil && target != nil {
		name, id := target.Name, target.ID
		s.later(func() {
			logf("voice: kept %q with voice instead of sending it to %s (%s, %s)", u.text, name, id, u.messageID)
		})
	}
}

// The caller holds s.mu.
func (s *Service) settle(messageID string) {
	if s.settled == nil {
		s.settled = map[string]bool{}
	}
	s.settled[messageID] = true
}

// sendKept sends an utterance voice kept to the selected session, in the
// person's words. It is the person's own action, so it works while muted.
// The caller holds s.op.
func (s *Service) sendKept(ctx context.Context, a Action) error {
	s.mu.Lock()
	kept, ok := s.kept[a.MessageID]
	s.unlock()
	if !ok {
		return errors.New("this call kept no utterance with that messageId")
	}
	if err := s.delegate(ctx, Action{Action: "delegate", AttemptID: a.AttemptID, Text: kept.text, MessageID: a.MessageID, keptFor: kept.targetID}, false); err != nil {
		return err
	}
	s.mu.Lock()
	delete(s.kept, a.MessageID)
	s.unlock()
	return nil
}

// deliverSpoken delivers queued spoken requests one at a time, and drops
// those whose call ended first.
func (s *Service) deliverSpoken() {
	for {
		s.mu.Lock()
		if len(s.spoken) == 0 {
			s.delivering = false
			s.unlock()
			return
		}
		next := s.spoken[0]
		s.spoken = s.spoken[1:]
		s.unlock()
		// Under s.op no transfer can move the call between this check and
		// the delivery.
		s.op.Lock()
		s.mu.Lock()
		v := &s.state.State
		switch {
		case next.attemptID != v.AttemptID || v.Phase != "connected":
			s.holdSpoken(next.messageID, errors.New("the call ended before this request was delivered"))
			_ = s.commit()
			s.op.Unlock()
			continue
		case v.Target == nil || v.Target.ID != next.target.ID:
			for _, u := range next.utterances {
				s.keepUtterance(u, &next.target)
			}
			_ = s.commit()
			s.op.Unlock()
			continue
		}
		s.unlock()
		err := s.delegate(s.background, Action{Action: "delegate", AttemptID: next.attemptID, Text: next.text, MessageID: next.messageID}, true)
		s.op.Unlock()
		s.mu.Lock()
		if err == nil {
			s.unlock()
			continue
		}
		if v.AttemptID == next.attemptID {
			v.fail("Spoken request was not delivered to the selected target: " + err.Error())
		}
		s.holdSpoken(next.messageID, err)
		_ = s.commit()
	}
}

// holdSpoken records a spoken request that was not delivered. The caller
// holds s.mu.
func (s *Service) holdSpoken(messageID string, err error) {
	params := map[string]any{"messageId": messageID, "error": err.Error()}
	if target := s.state.State.Target; target != nil {
		params["targetId"] = target.ID
	}
	s.appendEvent(Event{Method: "voice/delegation/held", Params: params})
}

// otherDelegation records a session-bound call's delegation that is not the
// deliver word, which the operator answers instead, so a live check can see
// how often the model's wording drifts. The caller holds s.mu.
func (s *Service) otherDelegation(input string) {
	target := s.state.State.Target
	input = clip(strings.TrimSpace(input), 200)
	s.appendEvent(Event{Method: "voice/delegation/not-deliver", Params: map[string]any{"targetId": target.ID, "input": input}})
	if logf := s.logf; logf != nil {
		name, id := target.Name, target.ID
		s.later(func() { logf("voice: a delegation on a call bound to %s (%s) was not deliver: %q", name, id, input) })
	}
}

// isDeliver reports whether a delegation's text is the deliver word. The host
// and the operator's rule (operatorDeliver) read it the same way, so a
// delegation is worked by exactly one of them: Codex marks nothing else on a
// delegation that says whose it is.
func isDeliver(input string) bool {
	word := strings.TrimFunc(strings.ToLower(input), func(r rune) bool { return unicode.IsSpace(r) || unicode.IsPunct(r) })
	return word == "deliver"
}
