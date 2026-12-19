package codexsurface

import (
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"syscall"
	"time"

	"github.com/zm2231/agenthail/internal/peerproc"
	"github.com/zm2231/agenthail/internal/proctable"
	"github.com/zm2231/agenthail/internal/surface"
)

// A command can detach itself (setsid, nohup, a trailing &) and outlive the
// turn, its terminal and the app-server. Codex names the thread in every
// command's environment and detached children inherit it, so archive finds
// them by that name.
var (
	leftoverGrace = 3 * time.Second
	leftoverKill  = time.Second
	leftoverPoll  = 50 * time.Millisecond
)

const (
	leftoverCommandsShown = 3
	leftoverCommandWidth  = 80
)

type processSource struct {
	self    int
	uid     int
	list    func() ([]proctable.Process, error)
	lookup  func(int) (proctable.Process, bool)
	environ func(int) ([]string, error)
	cwd     func(int) (string, error)
	kill    func(int, syscall.Signal) error
}

func localProcesses() processSource {
	return processSource{self: os.Getpid(), uid: os.Getuid(), list: proctable.List, lookup: proctable.Lookup, environ: proctable.Environ, cwd: peerproc.Cwd, kill: syscall.Kill}
}

// endLeftovers ends the processes on this machine that run for threadID and
// that its run's own stop did not reach, names the ones it could not check
// that run in folder, the thread's working directory, and says what it did;
// nil means there were none.
func (s processSource) endLeftovers(ctx context.Context, threadID, folder string) *surface.Leftovers {
	all, err := s.list()
	if err != nil {
		problem := fmt.Sprintf("could not check for processes this session left running: %v", err)
		return &surface.Leftovers{Problem: problem, Summary: problem}
	}
	if resolved, err := filepath.EvalSymlinks(folder); err == nil {
		folder = resolved
	}
	targets, unchecked := newProcessTable(all, s.self).leftovers(s, threadID, uuidV7Time(threadID), folder)
	if len(targets) == 0 && len(unchecked) == 0 {
		return nil
	}
	var alive []proctable.Process
	if len(targets) > 0 {
		s.signal(targets, threadID, syscall.SIGTERM)
		alive = s.waitGone(ctx, targets, leftoverGrace)
		if len(alive) > 0 {
			s.signal(alive, threadID, syscall.SIGKILL)
			alive = s.waitGone(ctx, alive, leftoverKill)
		}
	}
	return leftoverReport(targets, alive, unchecked)
}

// signal sends sig to each target that is still the process scanned and
// still acts for threadID: a process can exec into another program, keeping
// its PID and start time, so its identity is read again first. A target that
// leads its group gets the signal for the whole group only when, listed again
// now, every member of the group passes the same check; otherwise only the
// targets themselves get it.
func (s processSource) signal(targets []proctable.Process, threadID string, sig syscall.Signal) {
	scanned := map[int]string{}
	for _, target := range targets {
		scanned[target.PID] = target.Start
	}
	stillTarget := func(process proctable.Process) bool {
		if start, ok := scanned[process.PID]; !ok || start != process.Start {
			return false
		}
		env, err := s.environ(process.PID)
		return err == nil && callerThread(env) == threadID
	}
	members := map[int][]proctable.Process{}
	if all, err := s.list(); err == nil {
		for _, process := range all {
			members[process.PGID] = append(members[process.PGID], process)
		}
	}
	whole := func(pgid int) bool {
		if len(members[pgid]) == 0 {
			return false
		}
		for _, member := range members[pgid] {
			if !stillTarget(member) {
				return false
			}
		}
		return true
	}
	signalled := map[int]bool{}
	for _, target := range targets {
		current, ok := s.lookup(target.PID)
		if !ok || signalled[current.PGID] || !stillTarget(current) {
			continue
		}
		if current.PGID == current.PID && whole(current.PGID) {
			signalled[current.PGID] = true
			_ = s.kill(-current.PGID, sig)
			continue
		}
		_ = s.kill(current.PID, sig)
	}
}

func (s processSource) waitGone(ctx context.Context, targets []proctable.Process, wait time.Duration) []proctable.Process {
	deadline := time.Now().Add(wait)
	for {
		var alive []proctable.Process
		for _, target := range targets {
			if current, ok := s.lookup(target.PID); ok && current.Start == target.Start && !current.Zombie {
				alive = append(alive, target)
			}
		}
		if len(alive) == 0 || time.Now().After(deadline) {
			return alive
		}
		select {
		case <-ctx.Done():
			return alive
		case <-time.After(leftoverPoll):
		}
	}
}

type processTable struct {
	processes []proctable.Process
	byPID     map[int]proctable.Process
	// selfLine is the daemon and its ancestors.
	selfLine map[int]bool
	guarded  map[int]bool
}

func newProcessTable(processes []proctable.Process, self int) processTable {
	table := processTable{processes: processes, byPID: map[int]proctable.Process{}, selfLine: map[int]bool{}, guarded: map[int]bool{}}
	for _, process := range processes {
		table.byPID[process.PID] = process
	}
	for pid := self; pid > 0 && !table.selfLine[pid]; {
		table.selfLine[pid] = true
		process, ok := table.byPID[pid]
		if !ok {
			break
		}
		pid = process.PPID
	}
	for _, process := range processes {
		table.guarded[process.PID] = table.underRuntime(process.PID, self)
	}
	return table
}

// underRuntime reports whether pid is, or descends from, the daemon or a
// process that runs sessions: a Codex app-server or exec, a Claude or browser
// host, or an Agenthail daemon.
func (t processTable) underRuntime(pid, self int) bool {
	seen := map[int]bool{}
	for pid > 0 && !seen[pid] {
		seen[pid] = true
		if pid == self {
			return true
		}
		process, ok := t.byPID[pid]
		if !ok {
			return false
		}
		if sessionRuntime(process.Args) {
			return true
		}
		pid = process.PPID
	}
	return false
}

// leftovers are the same user's processes, outside the daemon's line and
// every runtime, whose identity resolves to threadID. A process whose
// environment cannot be read is passed over: on Linux only a process that
// made itself undumpable hides it, and on macOS one that has exited. macOS
// also hides it for its own signed programs, which is where a detached shell
// or sleep runs; such a process is unchecked when it looks left behind by a
// command since the thread began and works in the thread's folder, where
// Codex runs its commands.
func (t processTable) leftovers(s processSource, threadID string, began time.Time, folder string) (targets, unchecked []proctable.Process) {
	for _, process := range t.processes {
		if process.UID != s.uid || process.Zombie || t.selfLine[process.PID] || t.guarded[process.PID] {
			continue
		}
		env, err := s.environ(process.PID)
		switch {
		case err == nil && callerThread(env) == threadID:
			targets = append(targets, process)
		case errors.Is(err, proctable.ErrEnvironmentHidden) && t.leftBehind(process, began) && s.worksIn(process.PID, folder):
			unchecked = append(unchecked, process)
		}
	}
	return targets, unchecked
}

// leftBehind is a process started since began that launchd adopted, or whose
// group's leader launchd adopted or is gone.
func (t processTable) leftBehind(process proctable.Process, began time.Time) bool {
	if process.Started.Before(began) {
		return false
	}
	if process.PPID == 1 {
		return true
	}
	leader, ok := t.byPID[process.PGID]
	return !ok || leader.Zombie || leader.PPID == 1
}

func (s processSource) worksIn(pid int, folder string) bool {
	if folder == "" || !filepath.IsAbs(folder) {
		return false
	}
	cwd, err := s.cwd(pid)
	return err == nil && (cwd == folder || strings.HasPrefix(cwd, strings.TrimSuffix(folder, "/")+"/"))
}

// callerThread is the Codex thread a process's commands act for, resolved as
// the CLI resolves its caller: a process that names an Agenthail or Claude
// session first belongs to that session, whatever Codex thread it inherited.
func callerThread(env []string) string {
	values := map[string]string{}
	for _, entry := range env {
		name, value, _ := strings.Cut(entry, "=")
		values[name] = value
	}
	for _, identity := range surface.CallerIdentity {
		if value := values[identity.Variable]; value != "" {
			if identity.Surface != string(surface.KindCodex) {
				return ""
			}
			return value
		}
	}
	return ""
}

func sessionRuntime(args []string) bool {
	for i, arg := range args {
		rest := args[i+1:]
		switch {
		case strings.HasSuffix(arg, "/claude-host/host.mjs"), strings.HasSuffix(arg, "/browser-host/host.mjs"):
			return true
		case filepath.Base(arg) == "agenthail" && slices.Contains(rest, "daemon-run"):
			return true
		case filepath.Base(arg) == "codex" && (slices.Contains(rest, "app-server") || slices.Contains(rest, "exec")):
			return true
		}
	}
	return false
}

func leftoverReport(targets, alive, unchecked []proctable.Process) *surface.Leftovers {
	survived := map[int]bool{}
	for _, process := range alive {
		survived[process.PID] = true
	}
	var ended []proctable.Process
	for _, process := range targets {
		if !survived[process.PID] {
			ended = append(ended, process)
		}
	}
	report := &surface.Leftovers{Ended: len(ended), Commands: leftoverCommands(ended), Unchecked: len(unchecked)}
	var sentences, problems []string
	if len(ended) > 0 {
		sentences = append(sentences, fmt.Sprintf("ended %s this session left running: %s", processCount(len(ended)), strings.Join(report.Commands, ", ")))
	}
	if len(alive) > 0 {
		problems = append(problems, fmt.Sprintf("%s this session left running did not end: %s", processCount(len(alive)), strings.Join(leftoverCommands(alive), ", ")))
	}
	if len(unchecked) > 0 {
		problems = append(problems, fmt.Sprintf("could not check %s that may have been left running, since macOS hides the environment of its own programs: %s", processCount(len(unchecked)), strings.Join(leftoverCommands(unchecked), ", ")))
	}
	report.Problem = strings.Join(problems, "; ")
	report.Summary = strings.Join(append(sentences, problems...), "; ")
	return report
}

// leftoverCommands lists group leaders first, since a detached command's
// leader is the command the agent ran.
func leftoverCommands(processes []proctable.Process) []string {
	ordered := slices.Clone(processes)
	slices.SortStableFunc(ordered, func(a, b proctable.Process) int {
		return boolRank(a.PGID != a.PID) - boolRank(b.PGID != b.PID)
	})
	var commands []string
	for _, process := range ordered {
		command := process.CommandLine()
		if runes := []rune(command); len(runes) > leftoverCommandWidth {
			command = string(runes[:leftoverCommandWidth-1]) + "…"
		}
		if command == "" || slices.Contains(commands, command) {
			continue
		}
		commands = append(commands, command)
		if len(commands) == leftoverCommandsShown {
			break
		}
	}
	return commands
}

func boolRank(b bool) int {
	if b {
		return 1
	}
	return 0
}

func processCount(n int) string {
	if n == 1 {
		return "1 process"
	}
	return fmt.Sprintf("%d processes", n)
}
