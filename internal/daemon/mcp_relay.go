package daemon

import (
	"context"
	"strings"
)

type mcpRelayInput struct {
	mcpWrite
	Action  string `json:"action" jsonschema:"add, edit, pause, resume, remove or list."`
	From    string `json:"from,omitempty" jsonschema:"For add: the session whose replies are relayed."`
	To      string `json:"to,omitempty" jsonschema:"For add: the session that receives them. For edit: a new destination."`
	Pattern string `json:"pattern,omitempty" jsonschema:"For add or edit: a regular expression a reply must match; add's default is every reply."`
	Once    *bool  `json:"once,omitempty" jsonschema:"For add or edit: true stops after the first relayed reply; false on edit relays every match."`
	When    string `json:"when,omitempty" jsonschema:"For add or edit: goal_completed relays when the source's goal completes; turn_finished relays each reply."`
	RelayID int64  `json:"relayId,omitempty" jsonschema:"For edit, pause, resume or remove: the relay's id, as list shows it. Resume skips what the source said while paused and says how many replies it skipped."`
}

func (d *Daemon) mcpRelay(ctx context.Context, caller *mcpCaller, input mcpRelayInput) (any, error) {
	notice, err := roleGate(caller, "relay-any", "Changed a relay", "Relays route one session's replies into another; setting them up is for the person.")
	if err != nil {
		return nil, err
	}
	var request dashboardActionRequest
	action := strings.TrimSpace(input.Action)
	switch action {
	case "list":
		routes, err := d.Registry.ListRoutes()
		if err != nil {
			return nil, err
		}
		return map[string]any{"relays": routes}, nil
	case "add":
		from, err := d.mcpResolveSession(input.From)
		if err != nil {
			return nil, err
		}
		to, err := d.mcpResolveSession(input.To)
		if err != nil {
			return nil, err
		}
		request = dashboardActionRequest{Action: "relay-add", FromID: from.ID, ToID: to.ID, Pattern: input.Pattern, Once: input.Once, Handoff: strings.TrimSpace(input.When)}
	case "edit":
		if input.RelayID <= 0 {
			return nil, refuse("invalid", "relayId is required to edit a relay.")
		}
		request = dashboardActionRequest{Action: "relay-edit", RelayID: input.RelayID, Pattern: input.Pattern, Once: input.Once, Handoff: strings.TrimSpace(input.When)}
		if strings.TrimSpace(input.To) != "" {
			to, err := d.mcpResolveSession(input.To)
			if err != nil {
				return nil, err
			}
			request.ToID = to.ID
		}
	case "pause", "resume", "remove":
		if input.RelayID <= 0 {
			return nil, refuse("invalid", "relayId is required to "+action+" a relay.")
		}
		request = dashboardActionRequest{Action: "relay-" + action, RelayID: input.RelayID}
	default:
		return nil, refuse("invalid", "action is add, edit, pause, resume, remove or list.")
	}
	result, err := d.mcpAction(ctx, caller, "agenthail_relay", input.mcpWrite, request)
	d.noticeAfter(ctx, caller, notice, err)
	return result, err
}
