package voice

import (
	"context"
	"errors"
	"fmt"
	"strings"

	"github.com/zm2231/agenthail/internal/surface"
)

// targetChange is who moves voice to a target and when.
type targetChange int

const (
	// selectForCall chooses the target before a call starts.
	selectForCall targetChange = iota
	// transferByPhone moves the current call from the phone's controls.
	transferByPhone
	// transferBySpeech moves the current call because the realtime model
	// called a tool, which a muted call refuses.
	transferBySpeech
)

// selectTarget routes voice to a session, or back to the orchestrator for an
// empty request. A transfer moves the connected call; it returns the name the
// person knows the target by. The caller holds s.op.
func (s *Service) selectTarget(ctx context.Context, requested string, change targetChange) (string, error) {
	transfer, spoken := change != selectForCall, change == transferBySpeech
	s.mu.Lock()
	v := &s.state.State
	if spoken && v.InputMuted {
		s.unlock()
		return "", errInputMuted
	}
	if transfer && (v.Session == nil || !s.active()) {
		s.unlock()
		return "", errors.New("voice transfer requires the current call")
	}
	if !transfer && s.active() {
		s.unlock()
		return "", errors.New("end the current audio call before selecting a different voice target")
	}
	attemptID := v.AttemptID
	var session surface.Session
	if v.Session != nil {
		session = *v.Session
	}
	briefer := s.briefer
	callCtx, cancel := s.callContext(ctx)
	defer cancel()
	s.unlock()
	if !transfer {
		callCtx = ctx
	}
	requested = strings.TrimSpace(requested)
	var target *Target
	if requested != "" {
		if s.target == nil {
			return "", errors.New("session-bound voice targets are unavailable on this host")
		}
		var err error
		if target, err = s.target(callCtx, requested); err != nil {
			return "", err
		}
		if target == nil || target.Session == nil || target.Adapter == nil {
			return "", errors.New("target resolution returned no writable session")
		}
		if target.Session.Surface != surface.KindCodex && target.Session.Surface != surface.KindClaude {
			return "", errors.New("voice targets must be existing Codex or Claude sessions")
		}
		if err := surface.EnsureWritableSession(callCtx, target.Adapter, target.Session); err != nil {
			return "", err
		}
	}
	if spoken {
		if err := s.refuseMuted(); err != nil {
			return "", err
		}
	}
	var briefInfo *BriefInfo
	var outcomes map[string]TurnOutcome
	if transfer {
		text := "Voice has returned to the Agenthail orchestrator. Resume the normal Agenthail operations workflow and respond directly to the user. The earlier delivery rules no longer apply: never delegate the word deliver; hand each request to the orchestrator in the person's words."
		if target != nil {
			text = "Voice has transferred to the selected Agenthail session. From now on, these rules replace your earlier ones:\n\n" + deliverRules + "\n\nAgenthail gives you the session's correlated updates as developer messages. Speak those supplied updates concisely."
			var brief string
			if brief, briefInfo, outcomes = s.briefFor(callCtx, briefer, target.Session); brief != "" {
				text += "\n\n" + brief
			}
		}
		if target != nil {
			if err := s.tellOperator(callCtx, &session); err != nil {
				return "", fmt.Errorf("tell the orchestrator this call is bound to a session: %w", err)
			}
		}
		if err := s.provider.Request(callCtx, &session, "thread/realtime/appendText", map[string]any{"threadId": session.ID, "text": text, "role": "developer"}); err != nil {
			if target == nil {
				return "", fmt.Errorf("return voice to orchestrator: %w", err)
			}
			return "", fmt.Errorf("transfer voice to selected session: %w", err)
		}
	}
	s.mu.Lock()
	if transfer && (v.AttemptID != attemptID || !s.active() || v.Session == nil || v.Session.ID != session.ID) {
		s.unlock()
		return "", errors.New("the call ended before voice moved")
	}
	if !transfer && s.active() {
		s.unlock()
		return "", errors.New("end the current audio call before selecting a different voice target")
	}
	v.AudioProvider = "openai-realtime-via-codex"
	if target == nil {
		if transfer {
			s.routeMoved(nil)
		}
		v.Target, v.TargetLabel, v.CodingProvider, v.Brief = nil, "", "", nil
		s.inform("Voice is with the Agenthail orchestrator.")
		s.stopFollowing()
		if transfer {
			s.reported(nil, nil)
		}
		return "", s.commit()
	}
	if transfer {
		s.routeMoved(target)
	}
	v.Target, v.TargetLabel = target.Session, target.label()
	if transfer {
		v.Brief = briefInfo
		s.followTarget(target.Session, s.reported(target.Session, outcomes))
	}
	v.CodingProvider = string(target.Adapter.Name())
	if transfer {
		s.inform("Voice transferred to " + target.label() + ".")
	} else {
		s.inform("Selected " + target.label() + " for this voice call.")
	}
	return target.label(), s.commit()
}

func (s *Service) interruptTarget(ctx context.Context, a Action) error {
	s.mu.Lock()
	v := &s.state.State
	if a.AttemptID != v.AttemptID || v.Phase != "connected" || v.Target == nil || s.target == nil {
		s.unlock()
		return errors.New("select a connected target call before interrupting it")
	}
	if a.TargetID == "" {
		s.unlock()
		return errors.New("name the session to stop")
	}
	if a.TargetID != v.Target.ID || a.RouteMove == nil || *a.RouteMove != v.RouteMove {
		s.unlock()
		return errors.New("the call moved to another session; choose Stop selected session again")
	}
	targetID, sessionID := v.Target.ID, v.Session.ID
	callCtx, cancel := s.callContext(ctx)
	defer cancel()
	s.unlock()
	target, err := s.target(callCtx, targetID)
	if err != nil {
		return err
	}
	if target == nil || target.Session == nil || target.Adapter == nil || target.Session.ID != targetID {
		return errors.New("selected target is no longer available")
	}
	if err := surface.EnsureLiveProcessSession(callCtx, target.Adapter, target.Session); err != nil {
		return err
	}
	capabilities := surface.EffectiveCapabilities(target.Adapter, target.Session)
	if capabilities.ReadOnly {
		return errors.New(capabilities.ReadOnlyReason)
	}
	if !capabilities.Interrupt {
		return errors.New("selected target does not support interruption")
	}
	observation, err := target.Adapter.Observe(callCtx, target.Session)
	if err != nil {
		return fmt.Errorf("confirm selected target turn: %w", err)
	}
	if observation == nil || observation.Status != surface.StatusBusy || observation.ActiveTurnID == "" {
		return errors.New("selected target has no confirmed active turn to interrupt")
	}
	interrupter, ok := target.Adapter.(surface.TurnInterrupter)
	if !ok {
		return errors.New("selected target cannot confirm turn-specific interruption")
	}
	if err := interrupter.InterruptTurn(callCtx, target.Session, observation.ActiveTurnID); err != nil {
		return err
	}
	s.mu.Lock()
	if !s.sameCall(a.AttemptID, sessionID, targetID) {
		s.unlock()
		return nil
	}
	s.inform("Interrupt requested for " + target.label() + " turn " + observation.ActiveTurnID + ".")
	v.Events = append(v.Events, Event{Method: "voice/target/interrupt", Params: map[string]any{"targetId": target.Session.ID, "turnId": observation.ActiveTurnID}})
	return s.commit()
}

// The caller holds s.mu.
func (s *Service) routeMoved(to *Target) {
	v := &s.state.State
	from := v.Target
	if from == nil && to == nil || from != nil && to != nil && from.ID == to.Session.ID {
		return
	}
	s.keepHeard()
	v.RouteMove++
	params := map[string]any{"move": v.RouteMove}
	if from != nil {
		params["fromId"], params["fromName"], params["fromLabel"] = from.ID, from.Name, v.TargetLabel
	}
	if to != nil {
		params["targetId"], params["targetName"], params["targetLabel"] = to.Session.ID, to.Session.Name, to.label()
	}
	s.appendEvent(Event{Method: "voice/target/changed", Params: params})
}

// tellOperator gives the operator thread its rule for delegations Agenthail
// delivers. It is given again whenever a call becomes session-bound, since an
// operator created before the rule, or one that compacted, may lack it.
func (s *Service) tellOperator(ctx context.Context, session *surface.Session) error {
	item := map[string]any{"type": "message", "role": "developer", "content": []map[string]any{{"type": "input_text", "text": operatorDeliver}}}
	return s.provider.Request(ctx, session, "thread/inject_items", map[string]any{"threadId": session.ID, "items": []map[string]any{item}})
}
