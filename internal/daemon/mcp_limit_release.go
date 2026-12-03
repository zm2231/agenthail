package daemon

import "context"

type mcpLimitReleaseInput struct {
	mcpWrite
	SessionID string `json:"sessionId" jsonschema:"The session a usage limit stopped, by id or @alias."`
}

func (d *Daemon) mcpLimitRelease(ctx context.Context, caller *mcpCaller, input mcpLimitReleaseInput) (any, error) {
	if !caller.has("control.all") {
		return nil, refuse("forbidden", "agenthail_limit_release needs control.all.")
	}
	target, _, err := d.mcpReachTarget(ctx, caller, input.SessionID, reachMessage)
	if err != nil {
		return nil, err
	}
	return d.mcpAction(ctx, caller, "agenthail_limit_release", input.mcpWrite, dashboardActionRequest{Action: "limit-resume", SessionID: target.ID, SourceSessionID: caller.session.ID})
}
