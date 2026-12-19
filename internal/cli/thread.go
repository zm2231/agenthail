package cli

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/claudepick"
	"github.com/zm2231/agenthail/internal/surface"
)

type threadCreateOutput struct {
	OK         bool                `json:"ok"`
	Unknown    bool                `json:"unknown,omitempty"`
	Status     string              `json:"status,omitempty"`
	Code       string              `json:"code,omitempty"`
	Accepted   bool                `json:"accepted,omitempty"`
	Retryable  bool                `json:"retryable"`
	Detail     string              `json:"detail,omitempty"`
	Warning    string              `json:"warning,omitempty"`
	DeliveryID int64               `json:"deliveryId,omitempty"`
	Session    *surface.Session    `json:"session,omitempty"`
	Delivery   *surface.SendResult `json:"delivery,omitempty"`
	Alias      string              `json:"alias,omitempty"`
	Account    *claudepick.Pick    `json:"account,omitempty"`
	Worktree   *threadWorktree     `json:"worktree,omitempty"`
	TaskID     int64               `json:"taskId,omitempty"`
	Error      string              `json:"error,omitempty"`
}

type threadWorktree struct {
	Path   string `json:"path"`
	Branch string `json:"branch"`
	Base   string `json:"base"`
	Behind int    `json:"behind,omitempty"`
}

type threadCreateRequest struct {
	options  surface.SessionStartOptions
	surface  surface.SurfaceKind
	message  string
	cwd      string
	alias    string
	model    string
	approval string
	worktree bool
	task     bool
	item     string
	branch   string
	base     string
	jsonOut  bool
}

const threadNameMargin = 30 * time.Second

const threadUsage = `usage: agenthail thread create <codex|claude|ACP agent> "message" [--cwd <path>] [--alias <name>] [--model <name>] [--approval <untrusted|on-request|never>] [--effort <level>] [--mode <plan|default>] [--service-tier <tier>] [--output-schema <file>] [--name <name>] [--worktree [--branch <name>] [--base <ref>]] [--agent <name>] [--permission-mode <mode>] [--root <name|dir>] [--host <host>] [--from <session>] [--task] [--item <work item>] [--timeout <duration>] [--json]
       agenthail thread fork <target> [--model <model>] [--last-turn <id>] [--alias <name>] [--from <session>] [--json]
       agenthail thread <status|stop|resume|logs> <target> [--json]
       agenthail thread settings <target> [--json]
       agenthail thread account <target> <account id|auto|project> [--json]
       agenthail thread <archive|unarchive|pin|unpin> <target> [--json]
       agenthail thread snooze <target> (--until <time|duration> | --until-finished) [--json]
       agenthail thread wake <target> [--json]
       agenthail thread adopt <target> [--wait <duration>] [--stop-terminal] [--json]
       agenthail thread clean <target> [--remove-ignored <path>]... [--json]
       agenthail thread queue <target> <list|add|update|delete|reorder|start> [message] [--id <id>] [--ids <id,id>] [--client-id <stable-id>] [--cursor <cursor>] [--json]

Codex threads start on Codex Desktop when its bridge is reachable and on Codex's app-server daemon otherwise.
--host starts the thread on a paired host; --cwd is then a path on that host.
--task, from an agent's shell, records the thread as a task of the calling session, here or on the --host computer; the calling session waits on it with agenthail_wait and reads it with agenthail_result.
--item, from an agent's shell, starts the thread on a work item in the calling session's project: the thread holds it from its first turn, on whichever computer it runs, and its first message tells it to log to it. The item must be open or held by the calling session, which then hands it over.
--worktree starts the thread in a new git worktree beside the checkout, under .worktrees/, on a new branch (--branch, or <prefix><alias>, the prefix being the project's worktree-prefix or ah/) from --base, else the project's worktree-base (a remote's branch is fetched first), else the checkout's HEAD.
settings shows the model, effort, permission, Claude config root and proxy account a thread runs with, and where each was read from, without waking it.
account sends a thread's requests through one account of the proxy its config root or Codex home uses, keeping its config root: an account id from thread settings, auto to let the proxy choose, or project to follow its project's account.
clean removes a thread's worktree and branch when nothing in them would be lost, and otherwise keeps them and says why. Reporting a task and archiving do the same. Ignored files in build and package folders (node_modules, build, dist, target and the like) never keep a worktree. A worktree kept for other ignored files lists them; --remove-ignored, once per listed file, deletes exactly those with it, and it is kept again if the ignored files have changed.`

func (a *App) cmdThread(args []string) error {
	if hasFlag(args, "--help") {
		fmt.Println(threadUsage)
		return nil
	}
	if len(args) > 0 && threadMarks[args[0]] != "" {
		return a.cmdThreadArchive(args)
	}
	if len(args) > 0 && (args[0] == "snooze" || args[0] == "wake") {
		return a.cmdThreadSnooze(args)
	}
	if len(args) > 0 && args[0] == "adopt" {
		return a.cmdThreadAdopt(args)
	}
	if len(args) > 0 && args[0] == "clean" {
		return a.cmdThreadClean(args)
	}
	if len(args) > 0 && args[0] == "settings" {
		return a.cmdThreadSettings(args)
	}
	if len(args) > 0 && args[0] == "account" {
		return a.cmdThreadAccount(args)
	}
	if len(args) > 0 && args[0] != "create" {
		return a.cmdThreadOperation(args)
	}
	request, err := parseThreadCreateRequest(args)
	if err != nil {
		return err
	}
	if a.registry() == nil {
		return fmt.Errorf("registry not available")
	}
	creator, err := a.sourceSessionID(context.Background(), flagVal(args, "--from"))
	if err != nil {
		return err
	}
	hostText := strings.TrimSpace(flagVal(args, "--host"))
	if hostText != "" {
		local, err := a.isLocalHost(hostText)
		if err != nil {
			return err
		}
		if local {
			if request.cwd, err = resolveThreadCwd(request.cwd); err != nil {
				return err
			}
			request.options.Cwd = request.cwd
			hostText = ""
		}
	}
	return a.createThreadThroughDaemon(hostText, request, creator, args)
}

func printThreadWorktree(work *threadWorktree) {
	if work == nil {
		return
	}
	fmt.Printf("worktree: %s on %s from %s\n", work.Path, work.Branch, work.Base)
	switch {
	case work.Behind == 1:
		fmt.Printf("%s is 1 commit behind its upstream\n", work.Base)
	case work.Behind > 1:
		fmt.Printf("%s is %d commits behind its upstream\n", work.Base, work.Behind)
	}
}

func printPickedAccount(pick *claudepick.Pick) {
	if pick != nil {
		fmt.Printf("account: %s (%s)\n", pickTitle(*pick), pick.Reason)
	}
}

func emitThreadFailure(request threadCreateRequest, output threadCreateOutput, err error) error {
	if request.jsonOut {
		if encodeErr := emit(output); encodeErr != nil {
			return fmt.Errorf("write JSON output: %w", encodeErr)
		}
	}
	return err
}

func parseThreadCreateRequest(args []string) (threadCreateRequest, error) {
	if len(args) < 2 || args[0] != "create" {
		return threadCreateRequest{}, fmt.Errorf("%s", threadUsage)
	}
	request := threadCreateRequest{surface: surface.SurfaceKind(strings.ToLower(args[1])), jsonOut: hasFlag(args, "--json")}
	if request.surface == surface.KindNotion || request.surface == surface.KindAgent || request.surface == "" {
		return threadCreateRequest{}, fmt.Errorf("thread creation requires Codex, Claude or an ACP agent such as devin")
	}
	var positional []string
	positionalOnly := false
	for i := 2; i < len(args); i++ {
		arg := args[i]
		if positionalOnly {
			positional = append(positional, arg)
			continue
		}
		if arg == "--" {
			positionalOnly = true
			continue
		}
		switch arg {
		case "--message", "--cwd", "--alias", "--model", "--approval", "--timeout", "--effort", "--mode", "--service-tier", "--output-schema", "--name", "--branch", "--base", "--agent", "--permission-mode", "--root", "--host", "--from", "--item":
			i++
		case "--json", "--worktree", "--task":
		default:
			positional = append(positional, arg)
		}
	}
	messageFlag := flagVal(args, "--message")
	if messageFlag != "" && len(positional) > 0 {
		return threadCreateRequest{}, fmt.Errorf("provide the message either positionally or with --message, not both")
	}
	request.message = messageFlag
	if request.message == "" {
		request.message = strings.Join(positional, " ")
	}
	message, err := messageText(request.message)
	if err != nil {
		return threadCreateRequest{}, err
	}
	request.message = message
	request.message = strings.TrimSpace(request.message)
	if request.message == "" {
		return threadCreateRequest{}, fmt.Errorf("message is required\n%s", threadUsage)
	}
	request.cwd = strings.TrimSpace(flagVal(args, "--cwd"))
	if flagVal(args, "--host") == "" {
		resolvedCwd, err := resolveThreadCwd(request.cwd)
		if err != nil {
			return threadCreateRequest{}, err
		}
		request.cwd = resolvedCwd
	}
	request.alias = strings.TrimPrefix(strings.TrimSpace(flagVal(args, "--alias")), "@")
	request.model = strings.TrimSpace(flagVal(args, "--model"))
	request.approval = strings.TrimSpace(flagVal(args, "--approval"))
	if request.approval != "" && request.approval != "untrusted" && request.approval != "on-request" && request.approval != "never" {
		return threadCreateRequest{}, fmt.Errorf("approval must be untrusted, on-request, or never")
	}
	request.worktree = hasFlag(args, "--worktree")
	request.task = hasFlag(args, "--task")
	request.item = strings.TrimSpace(flagVal(args, "--item"))
	request.branch = strings.TrimSpace(flagVal(args, "--branch"))
	request.base = strings.TrimSpace(flagVal(args, "--base"))
	if !request.worktree && (request.branch != "" || request.base != "") {
		return threadCreateRequest{}, fmt.Errorf("--branch and --base need --worktree")
	}
	turnOptions, err := parseTurnOptions(args)
	if err != nil {
		return request, err
	}
	request.options = surface.SessionStartOptions{Message: request.message, Cwd: request.cwd, Model: request.model, ApprovalPolicy: request.approval, TurnOptions: turnOptions, LaunchSettings: parseLaunchSettings(args), Name: flagVal(args, "--name"), Agent: flagVal(args, "--agent"), PermissionMode: flagVal(args, "--permission-mode"), ConfigRoot: flagVal(args, "--root")}
	return request, nil
}

func resolveThreadCwd(value string) (string, error) {
	value = strings.TrimSpace(value)
	if value == "" {
		cwd, err := os.Getwd()
		if err != nil {
			return "", fmt.Errorf("resolve current directory: %w", err)
		}
		value = cwd
	} else if value == "~" || strings.HasPrefix(value, "~/") {
		home, err := os.UserHomeDir()
		if err != nil {
			return "", fmt.Errorf("find home directory: %w", err)
		}
		if value == "~" {
			value = home
		} else {
			value = filepath.Join(home, strings.TrimPrefix(value, "~/"))
		}
	}
	resolved, err := filepath.Abs(value)
	if err != nil {
		return "", fmt.Errorf("resolve working directory: %w", err)
	}
	info, err := os.Stat(resolved)
	if err != nil {
		return "", fmt.Errorf("working directory: %w", err)
	}
	if !info.IsDir() {
		return "", fmt.Errorf("working directory is not a directory")
	}
	return filepath.Clean(resolved), nil
}
