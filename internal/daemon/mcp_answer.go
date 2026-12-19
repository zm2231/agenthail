package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"github.com/zm2231/agenthail/internal/agentroles"
	"strings"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

type mcpAnswerInput struct {
	mcpWrite
	RequestID string            `json:"requestId" jsonschema:"The open request's id, as agenthail_requests lists it."`
	SessionID string            `json:"sessionId,omitempty" jsonschema:"For a request on another host: its session, as the notice names it."`
	Decision  string            `json:"decision,omitempty" jsonschema:"A permission request: allow, always (keep allowing with the rule the request offers; for the person's voice operator only), deny, never (keep denying) or stop (deny and end the turn). Any other ask: the id of the option you pick, as agenthail_requests lists it, or omit it and give answers or a message. Any: escalate passes it on. An agent's question: dismiss closes it without an answer, and message is an optional note its asker reads. A worker's wait (requestId turn:<id>, from its notice): snooze holds its reminders (default 60 minutes: I'll answer); escalate, with message saying why the person must decide, passes it to the person."`
	Message   string            `json:"message,omitempty" jsonschema:"With deny: why, which the session reads. On an agent's ask: a note. With escalate on a worker's wait: why the person must decide."`
	Answers   map[string]string `json:"answers,omitempty" jsonschema:"One answer per question, keyed by its text."`
	Content   json.RawMessage   `json:"content,omitempty" jsonschema:"With allow on an MCP server's input request: its form's field values."`
	Minutes   int               `json:"minutes,omitempty" jsonschema:"With snooze on a wait: remind again after 5 to 1440 minutes."`
	Until     *mcpUntilInput    `json:"until,omitempty" jsonschema:"With snooze on a wait, instead of minutes: remind again when this pr, release, task or condition happens."`
}

// An ask routed to a session is that session's to answer; the routing, not a
// capability, grants it. A permission request still needs the capability to
// answer requests at all.
func (d *Daemon) mcpAnswer(ctx context.Context, caller *mcpCaller, input mcpAnswerInput) (any, error) {
	askID := strings.TrimSpace(input.RequestID)
	if askID == "" {
		return nil, refuse("invalid", "requestId is required.")
	}
	response := surface.Response{Message: strings.TrimSpace(input.Message), Answers: input.Answers, Content: input.Content}
	choice := strings.TrimSpace(input.Decision)
	if choice != "" {
		response.Choices = []string{choice}
	}
	if (input.Minutes != 0 || input.Until != nil) && (!strings.HasPrefix(askID, turnWaitRequestPrefix) || choice != waitSnoozeChoice) {
		return nil, refuse("invalid", "minutes and until snooze a worker's wait: give them with decision snooze on requestId turn:<id>.")
	}
	if strings.HasPrefix(askID, turnWaitRequestPrefix) {
		if choice == askDismissChoice {
			return nil, refuse("forbidden", "Only the person dismisses a wait.")
		}
		return d.mcpPassOnTurnWait(ctx, caller, input, askID, response)
	}
	ask, found, err := d.Registry.Ask(askID)
	if err != nil {
		return nil, err
	}
	if !found {
		return d.mcpAnswerOnHost(ctx, caller, input, askID, choice, response)
	}
	if choice == askDismissChoice && ask.Origin == registry.AskOriginAgent {
		return d.mcpActionAs(ctx, caller, sessionPrincipal(caller.session.ID), "agenthail_answer", input.mcpWrite, dashboardActionRequest{Action: dismissDecisionAction, SessionID: ask.SessionID, RequestID: askID, Message: response.Message})
	}
	decision := caller.role.Decision("answer-for-person")
	forPerson := decision != agentroles.Ask
	if ask.Origin == registry.AskOriginPermission && choice != askEscalate {
		if !caller.has("requests.answer") {
			return nil, refuse("capability_missing", "This session may not answer requests.")
		}
		if choice == "always" && !forPerson {
			return nil, (&mcpRefusal{Code: "exceeds_ceiling", Message: "Always allow adds a lasting rule that can raise the session's permission mode; allow this one request instead.", Detail: map[string]any{"axis": "permission", "action": "answer-for-person"}}).about(ask.SessionID)
		}
	}
	p := sessionPrincipal(caller.session.ID)
	p.ForPerson = forPerson && choice != askEscalate
	result, err := d.mcpActionAs(ctx, caller, p, "agenthail_answer", input.mcpWrite, dashboardActionRequest{Action: "respond", SessionID: ask.SessionID, RequestID: askID, Decision: response})
	if decision == agentroles.Notify && choice != askEscalate {
		d.noticeAfter(ctx, caller, "Answered "+d.resolveDisplay(ask.SessionID)+"'s request as the person", err)
	}
	return result, err
}

func (d *Daemon) mcpAnswerOnHost(ctx context.Context, caller *mcpCaller, input mcpAnswerInput, askID, choice string, response surface.Response) (any, error) {
	missing := refuse("not_found", "No open request "+askID+".")
	if strings.TrimSpace(input.SessionID) == "" {
		return nil, missing
	}
	_, remote, err := d.mcpTargets(caller).Resolve(ctx, strings.TrimSpace(input.SessionID))
	if err != nil {
		var refusal *mcpRefusal
		if failure := mcpTargetRefusal(err); !errors.As(failure, &refusal) || refusal.Code != "not_found" {
			return nil, failure
		}
		return nil, missing
	}
	if remote == nil || !remote.Exact {
		return nil, missing
	}
	if choice == askDismissChoice {
		return d.mcpActionAs(ctx, caller, sessionPrincipal(caller.session.ID), "agenthail_answer", input.mcpWrite, dashboardActionRequest{Action: dismissDecisionAction, SessionID: remote.ID, RequestID: askID, Message: response.Message, SourceSessionID: caller.session.ID})
	}
	if choice != askEscalate && !caller.has("requests.answer") {
		return nil, refuse("capability_missing", "This session may not answer requests.")
	}
	if choice == "always" && caller.role.Decision("answer-for-person") == agentroles.Ask {
		return nil, (&mcpRefusal{Code: "exceeds_ceiling", Message: "Always allow adds a lasting rule that can raise the session's permission mode; allow this one request instead.", Detail: map[string]any{"axis": "permission", "action": "answer-for-person"}}).about(remote.ID)
	}
	return d.mcpActionAs(ctx, caller, sessionPrincipal(caller.session.ID), "agenthail_answer", input.mcpWrite, dashboardActionRequest{Action: "respond", SessionID: remote.ID, RequestID: askID, Decision: response, SourceSessionID: caller.session.ID})
}

func (d *Daemon) mcpPassOnTurnWait(ctx context.Context, caller *mcpCaller, input mcpAnswerInput, requestID string, response surface.Response) (any, error) {
	ref := strings.TrimSpace(input.SessionID)
	if ref == "" {
		return nil, refuse("invalid", "sessionId names the waiting session, as the notice does.")
	}
	local, remote, err := d.mcpTargets(caller).Resolve(ctx, ref)
	if err != nil {
		return nil, mcpTargetRefusal(err)
	}
	request := dashboardActionRequest{Action: "respond", RequestID: requestID, Decision: response}
	if response.Choices != nil && response.Choices[0] == waitSnoozeChoice {
		request.WaitSnooze = &waitSnoozeRequest{Minutes: input.Minutes, Until: input.Until}
	}
	switch {
	case remote != nil:
		request.SessionID, request.SourceSessionID = remote.ID, caller.session.ID
	case local != nil:
		request.SessionID = local.ID
	default:
		return nil, refuse("not_found", "No session "+ref+".")
	}
	return d.mcpActionAs(ctx, caller, sessionPrincipal(caller.session.ID), "agenthail_answer", input.mcpWrite, request)
}
