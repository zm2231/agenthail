// Package proctable lists this machine's processes with what it takes to tell
// them apart and end them: parent, process group, owner, start time and
// arguments, and reads a process's environment on request.
package proctable

import (
	"errors"
	"strings"
	"time"
)

type Process struct {
	PID  int
	PPID int
	PGID int
	UID  int
	// Start tells the process from a later one given the same PID.
	Start string
	// Started is when the process started, zero where the system does not
	// say.
	Started time.Time
	Zombie  bool
	Args    []string
}

func (p Process) CommandLine() string { return strings.Join(p.Args, " ") }

var ErrUnsupported = errors.New("this system cannot list its processes")

// ErrEnvironmentHidden is a process whose environment the system withholds:
// with System Integrity Protection on, macOS hides it for Apple's signed
// programs such as sh, zsh and sleep, even from the same user.
var ErrEnvironmentHidden = errors.New("the system hides this process's environment")

// List returns every process it can read. A process that exits while it is
// read is left out.
func List() ([]Process, error) { return list() }

func Lookup(pid int) (Process, bool) { return lookup(pid) }

// Environ returns a process's environment as NAME=value entries. Only the
// owner's processes, or root's view of all, can be read.
func Environ(pid int) ([]string, error) { return environ(pid) }
