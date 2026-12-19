package daemon

import (
	"context"
	"encoding/json"
	"strings"

	"github.com/zm2231/agenthail/internal/deliverypolicy"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

type mcpSendInput struct {
	mcpWrite
	Target    string `json:"target,omitempty" jsonschema:"A session id or @alias. Give exactly one of target, project or condition."`
	Project   string `json:"project,omitempty" jsonschema:"A project name or id, as agenthail_projects lists it, to reach its coordinator (starting its conversation if it has none)."`
	Condition string `json:"condition,omitempty" jsonschema:"A condition's name, such as forge free: signals it once, waking with message every session in your project whose turn waits on it with until."`
	Message   string `json:"message"`
	Mode      string `json:"mode,omitempty" jsonschema:"queue: a busy session gets it when its turn ends. now: steered into a busy session's turn where possible. Omitted: your identity's send mode if set, else the person's busy-delivery setting."`
	mcpAskPerson
}

func (d *Daemon) mcpSend(ctx context.Context, caller *mcpCaller, input mcpSendInput) (any, error) {
	if strings.TrimSpace(input.Message) == "" {
		return nil, refuse("invalid", "message is required.")
	}
	input.Mode = strings.TrimSpace(input.Mode)
	if input.Mode != "" && input.Mode != registry.SendModeQueue && input.Mode != registry.SendModeNow {
		return nil, refuse("invalid", "mode is queue or now.")
	}
	given := 0
	for _, field := range []string{input.Target, input.Project, input.Condition} {
		if strings.TrimSpace(field) != "" {
			given++
		}
	}
	if given != 1 {
		return nil, refuse("invalid", "Give exactly one of target, project or condition.")
	}
	if strings.TrimSpace(input.Condition) != "" {
		if input.Mode != "" {
			return nil, refuse("invalid", "mode is for a message to a session; a condition's signal wakes its waiters at once.")
		}
		return d.mcpSignalCondition(ctx, caller, input)
	}
	if strings.TrimSpace(input.Project) != "" {
		busyDelivery, err := d.sendBusyDelivery(caller, input.Mode, true)
		if err != nil {
			return nil, err
		}
		return d.mcpSendToLead(ctx, caller, input, busyDelivery)
	}
	target, notice, err := d.mcpReachTarget(ctx, caller, input.Target, reachMessage)
	if err != nil {
		busyDelivery, modeErr := d.sendBusyDelivery(caller, input.Mode, false)
		if modeErr != nil {
			return nil, modeErr
		}
		return d.mcpAskOnRefusal(ctx, caller, err, input.mcpAskPerson, dashboardActionRequest{Action: "send", Message: input.Message, BusyDelivery: busyDelivery})
	}
	result, err := d.sendReached(ctx, caller, target, notice, input.Message, input.Mode, input.mcpWrite)
	if err != nil {
		return nil, err
	}
	return json.RawMessage(result), nil
}

func (d *Daemon) sendReached(ctx context.Context, caller *mcpCaller, target *surface.Session, notice agentAction, message, mode string, write mcpWrite) (json.RawMessage, error) {
	leads, err := d.Registry.Leads(target.ID)
	if err != nil {
		return nil, err
	}
	busyDelivery, err := d.sendBusyDelivery(caller, mode, leads)
	if err != nil {
		return nil, err
	}
	result, err := d.mcpAction(ctx, caller, "agenthail_send", write, dashboardActionRequest{Action: "send", SessionID: target.ID, Message: message, SourceSessionID: caller.session.ID, BusyDelivery: busyDelivery})
	d.noticeAfter(ctx, caller, notice.done, err)
	return result, err
}

// sendBusyDelivery is how a send reaches a busy session: its mode, else
// steered into a lead's turn, else the identity's send mode the person set,
// else the person's busy-delivery setting as it stands now, so a message that
// waits in the queue keeps the choice it was sent under.
func (d *Daemon) sendBusyDelivery(caller *mcpCaller, mode string, toLead bool) (string, error) {
	if mode == "" && toLead {
		mode = registry.SendModeNow
	}
	if mode == "" && surface.IsAgentIdentityID(caller.session.ID) {
		set, err := d.Registry.IdentitySendMode(caller.session.ID)
		if err != nil {
			return "", err
		}
		mode = set
	}
	if mode == "" && d.busyPolicy() == deliverypolicy.Steer {
		mode = registry.SendModeNow
	}
	return busyDeliveryFor(mode), nil
}

func busyDeliveryFor(mode string) string {
	if mode == registry.SendModeNow {
		return string(deliverypolicy.Steer)
	}
	return string(deliverypolicy.Queue)
}
