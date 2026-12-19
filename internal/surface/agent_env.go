package surface

import (
	"os"
	"strings"

	"github.com/zm2231/agenthail/internal/buildtrack"
)

// callerIdentityVariables name the session a process's commands act for.
// Claude and Codex set them for their own tool commands; an agent Agenthail
// starts must not inherit its launcher's, or its commands would be
// attributed to the launcher's conversation.
var callerIdentityVariables = []string{
	"AGENTHAIL_SESSION_ID",
	"CLAUDE_CODE_SESSION_ID",
	"CLAUDE_CODE_BRIDGE_SESSION_ID",
	"CLAUDE_CODE_MESSAGING_SOCKET",
	"CLAUDE_CODE_MESSAGING_TOKEN",
	"CODEX_THREAD_ID",
}

// InsideAgentSession reports whether any caller identity variable is set.
// CLAUDECODE alone does not count: a command run with every identity
// variable unset acts as the person, wherever it runs.
func InsideAgentSession(getenv func(string) string) bool {
	for _, variable := range callerIdentityVariables {
		if getenv(variable) != "" {
			return true
		}
	}
	return false
}

// CallerIdentity is in resolution order; an empty Surface means an Agenthail session id.
var CallerIdentity = []struct{ Variable, Surface string }{
	{"AGENTHAIL_SESSION_ID", ""},
	{"CLAUDE_CODE_SESSION_ID", "claude"},
	{"CODEX_THREAD_ID", "codex"},
}

// AgentEnv returns env without the caller identity variables, with the Rust
// build wrapper set (buildtrack.Env).
func AgentEnv(env []string) []string {
	home, _ := os.UserHomeDir()
	return buildtrack.Env(withoutCallerIdentity(env), home)
}

func withoutCallerIdentity(env []string) []string {
	out := make([]string, 0, len(env))
	for _, entry := range env {
		name, _, _ := strings.Cut(entry, "=")
		inherited := false
		for _, variable := range callerIdentityVariables {
			inherited = inherited || name == variable
		}
		if !inherited {
			out = append(out, entry)
		}
	}
	return out
}

// AgentEnvArgv prefixes argv so the agent starts without the caller identity
// variables even when another process, such as a tmux server started
// earlier, supplies its environment.
func AgentEnvArgv(argv []string) []string {
	args := make([]string, 0, 5+2*len(callerIdentityVariables)+len(argv))
	args = append(args, "env")
	for _, variable := range callerIdentityVariables {
		args = append(args, "-u", variable)
	}
	home, _ := os.UserHomeDir()
	args = append(args, buildtrack.EnvArgs(os.Environ(), home)...)
	return append(args, argv...)
}
