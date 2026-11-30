package daemon

import (
	"context"

	"github.com/zm2231/agenthail/internal/broadcast"
)

func (d *Daemon) mcpSendToLead(ctx context.Context, caller *mcpCaller, input mcpSendInput, busyDelivery string) (any, error) {
	project, err := broadcast.FindProject(d.Registry, input.Project)
	if err != nil {
		return nil, refuse("not_found", err.Error())
	}
	return d.mcpAction(ctx, caller, "agenthail_send", input.mcpWrite, dashboardActionRequest{Action: "coordinator-send", Project: project.ID, Message: input.Message, SourceSessionID: caller.session.ID, BusyDelivery: busyDelivery})
}
