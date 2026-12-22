package cli

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"os"
	"slices"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/daemonapi"
)

const runUsage = `usage: agenthail run [--name <name>] [--until settled|turn] [--wait] [--output <dir>]... -- <command> [args...]
       agenthail run [--name <name>] [--until settled|turn] compose [-f <file>]... up [<up flags>]
       agenthail run stop <name>
       agenthail run list [--json]

Starts a dev server, compose project or build in this folder for your session.
It gets a free port in PORT and AGENTHAIL_PORT_<NAME>, logs to a file, and is
stopped when your work settles (--until settled, the default) or when this
turn completes (--until turn). --wait follows the output and exits with the
command's exit code.`

// ExitCode is an exit status a command passes on, such as the exit code of
// a build followed with --wait.
type ExitCode int

func (code ExitCode) Error() string { return fmt.Sprintf("exit status %d", int(code)) }

type runLaunch struct {
	ID    string `json:"id"`
	Name  string `json:"name"`
	Kind  string `json:"kind"`
	State string `json:"state"`
	Until string `json:"until"`
	Cwd   string `json:"cwd"`
	PID   int    `json:"pid"`
	Ports []struct {
		Name    string `json:"name"`
		Port    int    `json:"port"`
		Service string `json:"service"`
		Target  int    `json:"target"`
	} `json:"ports"`
	Listening      []int  `json:"listening"`
	ComposeProject string `json:"composeProject"`
	ExitCode       *int   `json:"exitCode"`
	StopReason     string `json:"stopReason"`
	Detail         string `json:"detail"`
	Log            string `json:"log"`
}

type runAnswer struct {
	Launch   *runLaunch        `json:"launch"`
	Launches []runLaunch       `json:"launches"`
	Env      map[string]string `json:"env"`
}

type runRequest struct {
	Op      string   `json:"op"`
	Name    string   `json:"name,omitempty"`
	Until   string   `json:"until,omitempty"`
	Argv    []string `json:"argv,omitempty"`
	Compose []string `json:"compose,omitempty"`
	Cwd     string   `json:"cwd,omitempty"`
	Env     []string `json:"env,omitempty"`
	Outputs []string `json:"outputs,omitempty"`
}

func parseRun(args []string) (runRequest, bool, bool, error) {
	var request runRequest
	wait, asJSON := false, false
	for i := 0; i < len(args); i++ {
		arg := args[i]
		value := func() (string, error) {
			if i+1 >= len(args) {
				return "", fmt.Errorf("flag %s requires a value", arg)
			}
			i++
			return args[i], nil
		}
		var err error
		switch arg {
		case "--":
			request.Op, request.Argv = "start", args[i+1:]
			if len(request.Argv) == 0 {
				return request, false, false, errors.New(runUsage)
			}
			return request, wait, asJSON, nil
		case "--name":
			request.Name, err = value()
		case "--until":
			request.Until, err = value()
		case "--output":
			var output string
			output, err = value()
			request.Outputs = append(request.Outputs, output)
		case "--wait":
			wait = true
		case "--json":
			asJSON = true
		case "compose":
			request.Op, request.Compose = "start", slices.Clone(args[i+1:])
			if request.Compose == nil {
				request.Compose = []string{}
			}
			return request, wait, asJSON, nil
		case "stop":
			if i+1 >= len(args) {
				return request, false, false, errors.New(runUsage)
			}
			request.Op, request.Name = "stop", args[i+1]
			return request, wait, asJSON || slices.Contains(args[i+2:], "--json"), nil
		case "list":
			request.Op = "list"
			return request, wait, asJSON || slices.Contains(args[i+1:], "--json"), nil
		default:
			return request, false, false, errors.New(runUsage)
		}
		if err != nil {
			return request, false, false, err
		}
	}
	return request, false, false, errors.New(runUsage)
}

func (a *App) cmdRun(args []string) error {
	request, wait, asJSON, err := parseRun(args)
	if err != nil {
		return err
	}
	if wait && request.Compose != nil {
		return errors.New("--wait follows a command to its exit; compose up runs until it is stopped")
	}
	if !a.agentEnvironment() {
		return errors.New("agenthail run starts commands for an agent session, which stops them when its work settles; run it from the session's shell")
	}
	if request.Op == "start" {
		if request.Cwd, err = os.Getwd(); err != nil {
			return err
		}
		request.Env = os.Environ()
	}
	ctx := context.Background()
	answer, err := a.runAction(ctx, request)
	if err != nil {
		return err
	}
	if asJSON && !wait {
		return emit(answer)
	}
	switch request.Op {
	case "list":
		if len(answer.Launches) == 0 {
			fmt.Println("nothing launched")
		}
		for _, launch := range answer.Launches {
			printLaunch(launch)
		}
		return nil
	case "stop":
		if answer.Launch != nil {
			printLaunch(*answer.Launch)
		}
		return nil
	}
	if answer.Launch == nil {
		return errors.New("the daemon did not say what it started")
	}
	started := *answer.Launch
	lifetime := "your work settles"
	if started.Until == "turn" {
		lifetime = "this turn completes"
	}
	fmt.Fprintf(os.Stderr, "started %s (%s), pid %d; log %s; it stops when %s, or with agenthail run stop %s\n", started.Name, started.ID, started.PID, started.Log, lifetime, started.Name)
	names := make([]string, 0, len(answer.Env))
	for name := range answer.Env {
		names = append(names, name)
	}
	slices.Sort(names)
	for _, name := range names {
		fmt.Fprintf(os.Stderr, "  %s=%s\n", name, answer.Env[name])
	}
	if !wait {
		return nil
	}
	return a.followLaunch(ctx, started)
}

func printLaunch(launch runLaunch) {
	var ports []string
	for _, port := range launch.Ports {
		if port.Service != "" {
			ports = append(ports, fmt.Sprintf("%s:%d->%d", port.Service, port.Port, port.Target))
		} else {
			ports = append(ports, fmt.Sprintf("%d", port.Port))
		}
	}
	line := fmt.Sprintf("%s  %s  %s", launch.Name, launch.State, launch.Kind)
	if len(ports) > 0 {
		line += "  ports " + strings.Join(ports, ",")
	}
	if len(launch.Listening) > 0 {
		listening := make([]string, len(launch.Listening))
		for i, port := range launch.Listening {
			listening[i] = fmt.Sprint(port)
		}
		line += "  listening " + strings.Join(listening, ",")
	}
	if launch.ComposeProject != "" {
		line += "  project " + launch.ComposeProject
	}
	if launch.ExitCode != nil {
		line += fmt.Sprintf("  exit %d", *launch.ExitCode)
	}
	if launch.Detail != "" {
		line += "  (" + launch.Detail + ")"
	}
	fmt.Printf("%s  log %s\n", line, launch.Log)
}

// followLaunch copies the launch's log to stdout until it ends and returns
// its exit code. Stopping this command leaves the launch running.
func (a *App) followLaunch(ctx context.Context, started runLaunch) error {
	log, err := os.Open(started.Log)
	if err != nil {
		return err
	}
	defer log.Close()
	for {
		if _, err := io.Copy(os.Stdout, log); err != nil {
			return err
		}
		answer, err := a.runAction(ctx, runRequest{Op: "list"})
		if err != nil {
			return err
		}
		index := slices.IndexFunc(answer.Launches, func(launch runLaunch) bool { return launch.ID == started.ID })
		if index < 0 {
			return fmt.Errorf("launch %s is no longer listed", started.ID)
		}
		current := answer.Launches[index]
		if current.State != "running" {
			if _, err := io.Copy(os.Stdout, log); err != nil {
				return err
			}
			switch {
			case current.ExitCode != nil && *current.ExitCode == 0:
				return nil
			case current.ExitCode != nil:
				return ExitCode(*current.ExitCode)
			}
			fmt.Fprintf(os.Stderr, "%s %s with no exit code recorded\n", current.Name, current.State)
			return ExitCode(1)
		}
		time.Sleep(300 * time.Millisecond)
	}
}

func (a *App) runAction(ctx context.Context, request runRequest) (runAnswer, error) {
	caller, err := a.agentCaller(ctx)
	if err != nil {
		return runAnswer{}, err
	}
	encoded, err := json.Marshal(request)
	if err != nil {
		return runAnswer{}, err
	}
	client, err := a.daemonAPI()
	if err != nil {
		return runAnswer{}, errAgentScopeDaemonDown
	}
	response, err := client.do(ctx, http.MethodPost, daemonapi.ScopePath, nil, daemonapi.ScopeRequest{SessionID: caller, Action: "run", Run: encoded}, nil)
	if err != nil {
		return runAnswer{}, err
	}
	defer response.Body.Close()
	body, err := io.ReadAll(io.LimitReader(response.Body, 8<<20))
	if err != nil {
		return runAnswer{}, err
	}
	if refusal := scopeRefusalOf(body); refusal != nil {
		return runAnswer{}, refusal
	}
	if response.StatusCode != http.StatusOK {
		return runAnswer{}, fmt.Errorf("agenthail run failed (%d): %s", response.StatusCode, strings.TrimSpace(string(body)))
	}
	var answer runAnswer
	if err := json.Unmarshal(body, &answer); err != nil {
		return runAnswer{}, fmt.Errorf("read the daemon's answer: %w", err)
	}
	return answer, nil
}
