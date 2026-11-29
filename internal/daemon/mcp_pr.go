package daemon

import "context"

type mcpPRInput struct {
	mcpWrite
	Action  string `json:"action" jsonschema:"link, unlink, watch or unwatch."`
	PR      string `json:"pr" jsonschema:"A pull request URL, or its number."`
	Repo    string `json:"repo,omitempty" jsonschema:"owner/name, for a number outside your folder's repository."`
	Item    string `json:"item,omitempty" jsonschema:"link: the work item it is for; default your one item in progress."`
	Project string `json:"project,omitempty" jsonschema:"link: the project whose ledger has the item, by name or id, when you hold an item with that id on two ledgers."`
	Session string `json:"session,omitempty" jsonschema:"A session you spawned or lead; default yourself."`
}

func (d *Daemon) mcpPR(ctx context.Context, caller *mcpCaller, input mcpPRInput) (any, error) {
	target := caller.session.ID
	var notice agentAction
	if input.Session != "" {
		controlled, told, err := d.mcpControlTarget(ctx, caller, input.Session)
		if err != nil {
			return nil, err
		}
		target, notice = controlled.ID, told
	}
	return d.mcpControlAction(ctx, caller, "agenthail_pr", input.mcpWrite, dashboardActionRequest{Action: "pr", SessionID: target, Op: input.Action, PR: input.PR, Repo: input.Repo, Item: input.Item, Project: input.Project}, notice)
}
