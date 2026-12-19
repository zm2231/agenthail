package daemon

import "context"

type mcpRunInput struct {
	Action  string   `json:"action" jsonschema:"start, stop or list."`
	Command []string `json:"command,omitempty" jsonschema:"start: the program and its arguments, run without a shell; [\"sh\",\"-c\",\"...\"] for a shell line."`
	Compose []string `json:"compose,omitempty" jsonschema:"start, in place of command: compose arguments ending in up and its flags, such as [\"-f\",\"compose.yaml\",\"up\"]."`
	Name    string   `json:"name,omitempty" jsonschema:"The launch's name, for stop and AGENTHAIL_PORT_<NAME>; default the program's name, or compose."`
	Until   string   `json:"until,omitempty" jsonschema:"settled (default) or turn."`
	Cwd     string   `json:"cwd,omitempty" jsonschema:"Absolute folder to run in; default your session's."`
}

func (d *Daemon) mcpRun(ctx context.Context, caller *mcpCaller, input mcpRunInput) (any, error) {
	return d.agentRun(ctx, caller, runRequest{Op: input.Action, Name: input.Name, Until: input.Until, Argv: input.Command, Compose: input.Compose, Cwd: input.Cwd})
}
