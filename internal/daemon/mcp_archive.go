package daemon

import "context"

type mcpArchiveInput struct {
	mcpWrite
	Target  string `json:"target" jsonschema:"A session id or @alias you spawned or, as coordinator, lead."`
	Restore bool   `json:"restore,omitempty" jsonschema:"Bring an archived session back instead."`
	mcpAskPerson
}

func (d *Daemon) mcpArchive(ctx context.Context, caller *mcpCaller, input mcpArchiveInput) (any, error) {
	action, reach := "session-archive", reachSession
	if input.Restore {
		action, reach = "session-unarchive", reachUnarchive
	}
	target, notice, err := d.mcpReachTarget(ctx, caller, input.Target, reach)
	if err != nil {
		return d.mcpAskOnRefusal(ctx, caller, err, input.mcpAskPerson, dashboardActionRequest{Action: action})
	}
	return d.mcpControlAction(ctx, caller, "agenthail_archive", input.mcpWrite, dashboardActionRequest{Action: action, SessionID: target.ID}, notice)
}
