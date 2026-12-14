package codexsurface

import (
	"os/exec"
	"strconv"
	"strings"
)

// RunningDesktopPID returns the pid of a running Codex Desktop, or 0.
func RunningDesktopPID() int {
	output, err := exec.Command("ps", "-axo", "pid=,command=").Output()
	if err != nil {
		return 0
	}
	return selectDesktopPID(string(output), CodexDesktopExecutables)
}

func selectDesktopPID(output string, expectedExecutables []string) int {
	for _, line := range strings.Split(output, "\n") {
		fields := strings.Fields(strings.TrimSpace(line))
		if len(fields) < 2 {
			continue
		}
		pid, err := strconv.Atoi(fields[0])
		if err != nil || pid <= 0 {
			continue
		}
		command := strings.TrimSpace(strings.TrimPrefix(strings.TrimSpace(line), fields[0]))
		for _, expectedExecutable := range expectedExecutables {
			if command == expectedExecutable || strings.HasPrefix(command, expectedExecutable+" ") {
				return pid
			}
		}
	}
	return 0
}
