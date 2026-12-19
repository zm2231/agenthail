package codexsurface

import (
	"os/exec"
	"strconv"
	"strings"
	"time"
	"unicode"
)

var listProcesses = func() string {
	output, err := exec.Command("ps", "-axo", "pid=,ppid=,etime=,command=").Output()
	if err != nil {
		return ""
	}
	return string(output)
}

type codexProcess struct {
	pid, ppid int
	age       time.Duration
	command   string
}

func parseProcesses(output string) []codexProcess {
	var processes []codexProcess
	for _, line := range strings.Split(output, "\n") {
		fields := strings.Fields(line)
		if len(fields) < 4 {
			continue
		}
		pid, pidErr := strconv.Atoi(fields[0])
		ppid, ppidErr := strconv.Atoi(fields[1])
		age, ageOK := parseElapsed(fields[2])
		if pidErr != nil || ppidErr != nil || !ageOK || pid <= 0 {
			continue
		}
		rest := strings.TrimSpace(line)
		for range 3 {
			rest = strings.TrimSpace(rest[strings.IndexFunc(rest, unicode.IsSpace):])
		}
		processes = append(processes, codexProcess{pid: pid, ppid: ppid, age: age, command: rest})
	}
	return processes
}

// parseElapsed reads ps's etime, [[dd-]hh:]mm:ss.
func parseElapsed(etime string) (time.Duration, bool) {
	days := 0
	if before, after, found := strings.Cut(etime, "-"); found {
		var err error
		if days, err = strconv.Atoi(before); err != nil {
			return 0, false
		}
		etime = after
	}
	var total time.Duration
	for _, part := range strings.Split(etime, ":") {
		value, err := strconv.Atoi(part)
		if err != nil {
			return 0, false
		}
		total = total*60 + time.Duration(value)
	}
	return total*time.Second + time.Duration(days)*24*time.Hour, true
}

func runningDesktop() (codexProcess, bool) {
	for _, process := range parseProcesses(listProcesses()) {
		if isDesktopCommand(process.command, CodexDesktopExecutables) {
			return process, true
		}
	}
	return codexProcess{}, false
}

// RunningDesktopPID returns the pid of a running Codex Desktop, or 0.
func RunningDesktopPID() int {
	desktop, _ := runningDesktop()
	return desktop.pid
}

// desktopRunsAppServer is whether Desktop's process tree holds an
// app-server of its own, which is how Desktop runs one when it is private.
func desktopRunsAppServer(desktop int) bool {
	processes := parseProcesses(listProcesses())
	inTree := map[int]bool{desktop: true}
	for grew := true; grew; {
		grew = false
		for _, process := range processes {
			if inTree[process.ppid] && !inTree[process.pid] {
				inTree[process.pid] = true
				grew = true
			}
		}
	}
	for _, process := range processes {
		if process.pid != desktop && inTree[process.pid] && strings.Contains(process.command, "app-server") {
			return true
		}
	}
	return false
}

func isDesktopCommand(command string, expectedExecutables []string) bool {
	for _, expected := range expectedExecutables {
		if command == expected || strings.HasPrefix(command, expected+" ") {
			return true
		}
	}
	return false
}
