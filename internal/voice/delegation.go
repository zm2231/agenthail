package voice

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/delivery"
	"github.com/zm2231/agenthail/internal/surface"
)

// delegatedSpeechTimeout lets a busy Codex delay an update rather than the call.
const delegatedSpeechTimeout = 15 * time.Second

// The caller holds s.op; the call's follower speaks the reply.
func (s *Service) delegate(ctx context.Context, a Action, spoken bool) error {
	s.mu.Lock()
	v := &s.state.State
	if err := s.delegationAllowed(a, spoken); err != nil {
		s.unlock()
		return err
	}
	targetID := v.Target.ID
	callCtx, cancel := s.callContext(ctx)
	defer cancel()
	s.unlock()
	target, err := s.target(callCtx, targetID)
	if err != nil {
		return err
	}
	if target == nil || target.Session == nil || target.Adapter == nil {
		return errors.New("selected target is no longer available")
	}
	if !target.Adapter.Capabilities().Stream {
		return errors.New("selected target cannot return correlated voice updates")
	}
	f, err := s.readyFollower(callCtx, targetID)
	if err != nil {
		return err
	}
	waker, ok := target.Adapter.(surface.Waker)
	woke := ok && waker.NeedsWake(callCtx, target.Session)
	s.mu.Lock()
	if err := s.delegationAllowed(a, spoken); err != nil || v.Target.ID != targetID || s.follow != f {
		s.unlock()
		if err == nil {
			err = errors.New("the voice target changed before the request was sent")
		}
		return err
	}
	s.state.Messages = append(s.state.Messages, a.MessageID)
	attemptID, sourceID := v.AttemptID, v.Session.ID
	if woke {
		s.inform("Waking up " + target.label() + ".")
	}
	f.pending++
	s.stage()
	s.unlock()
	if err := s.flush(); err != nil {
		s.mu.Lock()
		s.settleDelegation(f, a.MessageID, "", nil)
		s.unlock()
		return err
	}
	addressed := *target.Session
	receipt, err := s.dispatcher.DeliverWithoutQueue(callCtx, target.Adapter, target.Session, a.Text, "voice:"+attemptID+":"+a.MessageID, surface.SendOptions{SourceSessionID: sourceID, Author: surface.AuthorPerson})
	s.mu.Lock()
	held, sent := "", false
	switch {
	case err != nil:
		s.settleDelegation(f, a.MessageID, "", nil)
	default:
		if held, sent = heldReason(target, addressed, receipt); held != "" {
			s.settleDelegation(f, a.MessageID, "", heldIDs(receipt, target.Session.ID))
		} else {
			s.settleDelegation(f, a.MessageID, receipt.TurnID, nil)
			s.keepRequest(requestRecord{MessageID: a.MessageID, TargetID: addressed.ID, TurnID: receipt.TurnID, Prompt: a.Text})
		}
	}
	if !s.sameCall(attemptID, sourceID, targetID) {
		if err == nil {
			// It was sent: say so, so the call never shows it as unsent.
			stage := "dispatched"
			if held != "" {
				stage = "held"
			}
			s.appendDelegationEvent(a.MessageID, target.Session, receipt, stage)
			err = errors.New("the call ended or moved before the request's reply could be followed")
		}
		_ = s.commit()
		return err
	}
	if target.Session.ID != addressed.ID {
		reached := &Target{Session: target.Session, Adapter: target.Adapter}
		s.routeMoved(reached)
		v.Target, v.TargetLabel = reached.Session, reached.label()
		s.followTarget(target.Session, nil)
		if next := s.follow; next != nil {
			next.hold(f.held)
		}
	}
	if err != nil {
		s.unlock()
		return err
	}
	if held != "" {
		s.appendDelegationEvent(a.MessageID, target.Session, receipt, "held")
		if sent {
			s.inform(held)
		} else {
			v.fail(held)
		}
		return s.commit()
	}
	if woke {
		s.inform("Woke " + (&Target{Session: &addressed, Alias: target.Alias}).label() + " and sent the request.")
	}
	s.appendDelegationEvent(a.MessageID, target.Session, receipt, "dispatched")
	return s.commit()
}

// A request sent before the follower subscribes would lose the start of its reply.
func (s *Service) readyFollower(ctx context.Context, targetID string) (*follower, error) {
	s.mu.Lock()
	f := s.follow
	s.unlock()
	if f == nil || f.target.ID != targetID {
		return nil, errors.New("voice is not following the selected session's replies")
	}
	select {
	case <-f.ready:
	case <-ctx.Done():
		return nil, ctx.Err()
	}
	if f.err != nil {
		return nil, fmt.Errorf("voice cannot follow the selected session: %w", f.err)
	}
	return f, nil
}

func heldReason(target *Target, addressed surface.Session, receipt *delivery.Receipt) (string, bool) {
	reached := receipt.Evidence == surface.EvidenceDelivered || receipt.Evidence == surface.EvidenceTransportAccepted
	peer := surface.RouteFor(target.Adapter, target.Session, surface.AuthorPerson).TransportOnly()
	switch {
	case reached && (target.Session.ID != addressed.ID || peer && (receipt.TurnID == "" || receipt.TurnID == target.Session.ID)):
		return "Sent to " + (&Target{Session: &addressed, Alias: target.Alias}).label() + ". Voice cannot follow this session's reply; read it in the session transcript.", true
	case peer && reached:
		return "", false
	case receipt.Evidence != surface.EvidenceDelivered:
		return "Target is " + string(receipt.Evidence) + "; no uncorrelated reply will be spoken.", false
	case receipt.TurnID == "" || receipt.TurnID == target.Session.ID:
		return "Target did not provide an authoritative turn ID; no uncorrelated reply will be spoken.", false
	}
	return "", false
}

// The caller holds s.mu.
func (s *Service) delegationAllowed(a Action, spoken bool) error {
	v := &s.state.State
	if a.AttemptID != v.AttemptID || v.Phase != "connected" {
		return errors.New("delegation requires the current connected voice call")
	}
	if spoken && v.InputMuted {
		return errSpokenWhileMuted
	}
	if strings.TrimSpace(a.Text) == "" || len(a.Text) > 16<<10 || a.MessageID == "" || len(a.MessageID) > 128 {
		return errors.New("delegation text and a unique messageId are required")
	}
	if v.Target == nil || s.target == nil {
		return errors.New("select a target session before delegating")
	}
	if a.keptFor != "" && v.Target.ID != a.keptFor {
		return errors.New("the call has moved to another session since this was said; say it again there")
	}
	for _, id := range s.state.Messages {
		if id == a.MessageID {
			return errors.New("message already submitted; inspect its outcome before sending again")
		}
	}
	return nil
}

// ctx is the follower's, so a target change cancels an update not yet handed over.
func (s *Service) speakDelegation(ctx context.Context, attemptID, messageID string, target *surface.Session, turnID, text, stage string) bool {
	s.mu.Lock()
	v := &s.state.State
	if v.AttemptID != attemptID || v.Phase != "connected" || v.Target == nil || v.Target.ID != target.ID || v.Session == nil {
		s.unlock()
		return false
	}
	session := *v.Session
	s.unlock()
	ctx, done := context.WithTimeout(ctx, s.speechTimeout)
	defer done()
	err := s.provider.Request(ctx, &session, "thread/realtime/appendText", map[string]any{"threadId": session.ID, "text": text, "role": "developer"})
	s.mu.Lock()
	if !s.sameCall(attemptID, session.ID, target.ID) {
		s.unlock()
		return false
	}
	if err != nil {
		v.fail("Correlated " + stage + " update could not be handed to realtime audio: " + err.Error())
		s.appendDelegationEvent(messageID, target, &delivery.Receipt{Evidence: surface.EvidenceFailed, SessionID: target.ID, TurnID: turnID}, stage+"-failed")
	} else {
		s.appendDelegationEvent(messageID, target, &delivery.Receipt{Evidence: surface.EvidenceDelivered, SessionID: target.ID, TurnID: turnID}, stage)
	}
	_ = s.commit()
	return err == nil
}

func (s *Service) recordDelegationFailure(attemptID, messageID, targetID string, err error) {
	s.mu.Lock()
	if s.state.State.Session == nil || !s.sameCall(attemptID, s.state.State.Session.ID, targetID) {
		s.unlock()
		return
	}
	s.state.State.fail("Correlated target update ended without a final spoken result: " + err.Error())
	s.appendEvent(Event{Method: "voice/delegation/failed", Params: map[string]any{"messageId": messageID, "targetId": targetID, "error": err.Error()}})
	_ = s.commit()
}

func (s *Service) appendDelegationEvent(messageID string, target *surface.Session, receipt *delivery.Receipt, stage string) {
	s.appendEvent(Event{Method: "voice/delegation/" + stage, Params: map[string]any{"messageId": messageID, "targetId": target.ID, "turnId": receipt.TurnID, "evidence": receipt.Evidence}})
}
