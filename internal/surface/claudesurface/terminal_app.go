package claudesurface

import (
	"strings"

	"github.com/zm2231/agenthail/internal/proctable"
)

var terminalPrograms = map[string]string{
	"Apple_Terminal": "Terminal",
	"iTerm.app":      "iTerm2",
	"vscode":         "VS Code",
	"WezTerm":        "WezTerm",
	"ghostty":        "Ghostty",
	"tmux":           "tmux",
	"WarpTerminal":   "Warp",
	"zed":            "Zed",
}

// terminalApp names the terminal program process pid runs in, from the
// TERM_PROGRAM its terminal set, or "" when the platform does not tell.
func terminalApp(pid int) string {
	program := processEnv(pid, "TERM_PROGRAM")
	if name, ok := terminalPrograms[program]; ok {
		return name
	}
	return program
}

func processEnv(pid int, name string) string {
	env, _ := proctable.Environ(pid)
	for _, entry := range env {
		if value, ok := strings.CutPrefix(entry, name+"="); ok {
			return value
		}
	}
	return ""
}
