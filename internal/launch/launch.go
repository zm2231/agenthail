// Package launch starts the servers, compose projects and builds agents run
// through Agenthail, finds them again after a daemon restart, and stops them.
// Only what it started is ever signalled: a process group is taken as a
// launch's while its leader keeps the recorded start time, or, once the
// leader has exited, while a member carries the launch's marker variable.
package launch

import (
	"context"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"syscall"
	"time"

	"github.com/zm2231/agenthail/internal/poll"
	"github.com/zm2231/agenthail/internal/proctable"
)

// MarkerVariable names the launch in every process it starts, which inherit it.
const MarkerVariable = "AGENTHAIL_LAUNCH_ID"

type Spec struct {
	ID      string
	Argv    []string
	Cwd     string
	Env     []string
	LogPath string
}

type Started struct {
	Cmd   *exec.Cmd
	Group Group
}

// Group is what tells a launch's processes from any other.
type Group struct {
	ID    string
	PGID  int
	Start string
}

// Start runs the command in a session of its own, so it outlives the daemon
// and its group can be stopped whole, with its output appended to the log.
func Start(spec Spec) (Started, error) {
	if len(spec.Argv) == 0 {
		return Started{}, errors.New("no command to run")
	}
	program, err := LookPath(spec.Argv[0], spec.Env, spec.Cwd)
	if err != nil {
		return Started{}, err
	}
	if err := os.MkdirAll(filepath.Dir(spec.LogPath), 0o700); err != nil {
		return Started{}, err
	}
	log, err := os.OpenFile(spec.LogPath, os.O_CREATE|os.O_WRONLY|os.O_APPEND, 0o600)
	if err != nil {
		return Started{}, err
	}
	defer log.Close()
	stdin, err := os.Open(os.DevNull)
	if err != nil {
		return Started{}, err
	}
	defer stdin.Close()
	cmd := exec.Command(program, spec.Argv[1:]...)
	cmd.Args[0] = spec.Argv[0]
	cmd.Dir = spec.Cwd
	cmd.Env = append(slices.Clone(spec.Env), MarkerVariable+"="+spec.ID)
	cmd.Stdin, cmd.Stdout, cmd.Stderr = stdin, log, log
	cmd.SysProcAttr = &syscall.SysProcAttr{Setsid: true}
	if err := cmd.Start(); err != nil {
		return Started{}, err
	}
	group := Group{ID: spec.ID, PGID: cmd.Process.Pid}
	if process, ok := proctable.Lookup(cmd.Process.Pid); ok {
		group.Start = process.Start
	}
	return Started{Cmd: cmd, Group: group}, nil
}

// LookPath finds program on the PATH the launch will run with, not the
// daemon's, which a service manager sets.
func LookPath(program string, env []string, cwd string) (string, error) {
	if strings.Contains(program, "/") {
		if !filepath.IsAbs(program) {
			program = filepath.Join(cwd, program)
		}
		if executable(program) {
			return program, nil
		}
		return "", fmt.Errorf("%s is not an executable file", program)
	}
	for _, dir := range filepath.SplitList(envValue(env, "PATH")) {
		if dir == "" {
			dir = "."
		}
		if !filepath.IsAbs(dir) {
			dir = filepath.Join(cwd, dir)
		}
		if candidate := filepath.Join(dir, program); executable(candidate) {
			return candidate, nil
		}
	}
	return "", fmt.Errorf("%s was not found on the PATH", program)
}

func executable(path string) bool {
	info, err := os.Stat(path)
	return err == nil && !info.IsDir() && info.Mode()&0o111 != 0
}

func envValue(env []string, name string) string {
	value := ""
	for _, entry := range env {
		if key, v, ok := strings.Cut(entry, "="); ok && key == name {
			value = v
		}
	}
	return value
}

func marked(pid int, id string) bool {
	env, err := proctable.Environ(pid)
	return err == nil && envValue(env, MarkerVariable) == id
}

// Members are the live processes of the group, or none when the group is not
// the launch's: its leader's start time changed, or with the leader gone no
// member carries the marker. A group keeps its id while any member lives, so
// one verified member vouches for the rest.
func (g Group) Members(all []proctable.Process) (members []proctable.Process, verified bool) {
	for _, process := range all {
		if process.PGID == g.PGID && !process.Zombie {
			members = append(members, process)
		}
	}
	for _, process := range members {
		if process.PID == g.PGID {
			if g.Start != "" && process.Start == g.Start {
				return members, true
			}
			return nil, false
		}
	}
	for _, process := range members {
		if marked(process.PID, g.ID) {
			return members, true
		}
	}
	return nil, false
}

// escaped are processes that left the group, such as a daemonizing server,
// and still carry the marker.
func (g Group) escaped(all []proctable.Process) []proctable.Process {
	uid := os.Getuid()
	var out []proctable.Process
	for _, process := range all {
		if process.PGID != g.PGID && !process.Zombie && process.UID == uid && process.PID != os.Getpid() && marked(process.PID, g.ID) {
			out = append(out, process)
		}
	}
	return out
}

// Alive is whether any process of the group is running.
func (g Group) Alive() (bool, error) {
	if g.PGID <= 0 {
		return false, nil
	}
	all, err := proctable.List()
	if err != nil {
		return false, err
	}
	members, _ := g.Members(all)
	return len(members) > 0, nil
}

// PIDs are the group's live processes, for telling its listening ports.
func (g Group) PIDs() (map[int]bool, error) {
	all, err := proctable.List()
	if err != nil {
		return nil, err
	}
	members, _ := g.Members(all)
	pids := make(map[int]bool, len(members))
	for _, process := range members {
		pids[process.PID] = true
	}
	return pids, nil
}

// StopGrace is how long a launch has to exit after SIGTERM before SIGKILL.
const StopGrace = 10 * time.Second

const killWait = 3 * time.Second

// Stop sends SIGTERM to the group and to processes that left it, waits grace
// for them to exit, then sends SIGKILL. It returns the processes still left.
func (g Group) Stop(ctx context.Context, grace time.Duration) ([]proctable.Process, error) {
	if g.PGID <= 0 {
		return nil, nil
	}
	all, err := proctable.List()
	if err != nil {
		return nil, err
	}
	members, verified := g.Members(all)
	strays := g.escaped(all)
	if len(members) == 0 && len(strays) == 0 {
		return nil, nil
	}
	signal := func(sig syscall.Signal) {
		if verified {
			_ = syscall.Kill(-g.PGID, sig)
		}
		for _, process := range strays {
			if current, ok := proctable.Lookup(process.PID); ok && current.Start == process.Start {
				_ = syscall.Kill(process.PID, sig)
			}
		}
	}
	left := func() []proctable.Process {
		all, err := proctable.List()
		if err != nil {
			return append(members, strays...)
		}
		remaining, _ := g.Members(all)
		for _, process := range strays {
			if current, ok := proctable.Lookup(process.PID); ok && current.Start == process.Start && !current.Zombie {
				remaining = append(remaining, current)
			}
		}
		return remaining
	}
	wait := func(within time.Duration) []proctable.Process {
		var remaining []proctable.Process
		waitCtx, cancel := context.WithTimeout(ctx, within)
		defer cancel()
		_ = poll.Until(waitCtx, 100*time.Millisecond, func() (bool, error) {
			remaining = left()
			return len(remaining) == 0, nil
		})
		return remaining
	}
	signal(syscall.SIGTERM)
	if remaining := wait(grace); len(remaining) == 0 {
		return nil, nil
	}
	signal(syscall.SIGKILL)
	return wait(killWait), nil
}
