// Package launch starts the servers, compose projects and builds agents run
// through Agenthail, finds them again after a daemon restart, and stops them.
// Only what it started is ever signalled: a process is a launch's while it is
// the group leader with the recorded start time, or a member of that leader's
// group, or carries the launch's marker, a secret only the launch's processes
// and the registry hold.
package launch

import (
	"context"
	"crypto/rand"
	"encoding/hex"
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

// MarkerVariable carries the launch's marker into every process it starts,
// which inherit it.
const MarkerVariable = "AGENTHAIL_LAUNCH_KEY"

type Spec struct {
	Marker  string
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
	Marker string
	PGID   int
	Start  string
}

// NewMarker is an unguessable marker for a new launch. It is never shown, so
// no process can carry it unless a launch passed it down.
func NewMarker() (string, error) {
	raw := make([]byte, 16)
	if _, err := rand.Read(raw); err != nil {
		return "", err
	}
	return hex.EncodeToString(raw), nil
}

// Start runs the command in a session of its own, so it outlives the daemon
// and its group can be stopped whole, with its output appended to the log.
func Start(spec Spec) (Started, error) {
	if len(spec.Argv) == 0 || spec.Marker == "" {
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
	cmd.Env = append(slices.DeleteFunc(slices.Clone(spec.Env), func(entry string) bool { return strings.HasPrefix(entry, MarkerVariable+"=") }), MarkerVariable+"="+spec.Marker)
	cmd.Stdin, cmd.Stdout, cmd.Stderr = stdin, log, log
	cmd.SysProcAttr = &syscall.SysProcAttr{Setsid: true}
	if err := cmd.Start(); err != nil {
		return Started{}, err
	}
	group := Group{Marker: spec.Marker, PGID: cmd.Process.Pid}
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

// Table is this host's processes at one moment, with the marker each of this
// user's processes carries, read once for every launch checked against it.
type Table struct {
	all     []proctable.Process
	markers map[int]string
}

// Snapshot reads the process table and the markers of this user's processes.
func Snapshot() (Table, error) {
	all, err := proctable.List()
	if err != nil {
		return Table{}, err
	}
	table := Table{all: all, markers: map[int]string{}}
	uid, self := os.Getuid(), os.Getpid()
	for _, process := range all {
		if process.Zombie || process.UID != uid || process.PID == self {
			continue
		}
		if env, err := proctable.Environ(process.PID); err == nil {
			if marker := envValue(env, MarkerVariable); marker != "" {
				table.markers[process.PID] = marker
			}
		}
	}
	return table, nil
}

// Processes are the launch's live processes: its group, when the leader keeps
// its start time or, with the leader gone, a member carries the marker, since
// a group keeps its id while any member lives; and every process elsewhere
// that carries the marker, such as a server that daemonized.
func (g Group) Processes(t Table) (processes []proctable.Process, groupVerified bool) {
	var members []proctable.Process
	for _, process := range t.all {
		if g.PGID > 0 && process.PGID == g.PGID && !process.Zombie {
			members = append(members, process)
		}
	}
	leaderSeen := false
	for _, process := range members {
		if process.PID == g.PGID {
			leaderSeen = true
			groupVerified = g.Start != "" && process.Start == g.Start
		}
	}
	if !leaderSeen {
		groupVerified = slices.ContainsFunc(members, func(process proctable.Process) bool { return g.Marker != "" && t.markers[process.PID] == g.Marker })
	}
	if groupVerified {
		processes = members
	}
	for _, process := range t.all {
		if process.Zombie || g.Marker == "" || t.markers[process.PID] != g.Marker {
			continue
		}
		if !groupVerified || process.PGID != g.PGID {
			processes = append(processes, process)
		}
	}
	return processes, groupVerified
}

// StopGrace is how long a launch has to exit after SIGTERM before SIGKILL.
const StopGrace = 10 * time.Second

const killWait = 3 * time.Second

// Stop sends SIGTERM to the launch's processes, waits grace for them to
// exit, then sends SIGKILL. It returns the processes still left.
func (g Group) Stop(ctx context.Context, grace time.Duration) ([]proctable.Process, error) {
	table, err := Snapshot()
	if err != nil {
		return nil, err
	}
	targets, groupVerified := g.Processes(table)
	if len(targets) == 0 {
		return nil, nil
	}
	same := func(process proctable.Process) (proctable.Process, bool) {
		current, ok := proctable.Lookup(process.PID)
		return current, ok && current.Start == process.Start && !current.Zombie
	}
	signal := func(sig syscall.Signal) {
		if groupVerified {
			_ = syscall.Kill(-g.PGID, sig)
		}
		for _, process := range targets {
			if _, ok := same(process); ok {
				_ = syscall.Kill(process.PID, sig)
			}
		}
	}
	left := func() []proctable.Process {
		var remaining []proctable.Process
		if groupVerified {
			if all, err := proctable.List(); err == nil {
				for _, process := range all {
					if process.PGID == g.PGID && !process.Zombie {
						remaining = append(remaining, process)
					}
				}
			}
		}
		for _, process := range targets {
			if current, ok := same(process); ok && !(groupVerified && current.PGID == g.PGID) {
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
