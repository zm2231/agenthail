package proctable

import (
	"bytes"
	"encoding/binary"
	"errors"
	"fmt"
	"strconv"
	"time"

	"golang.org/x/sys/unix"
)

// SZOMB from <sys/proc.h>.
const darwinZombie = 5

func list() ([]Process, error) {
	all, err := unix.SysctlKinfoProcSlice("kern.proc.all")
	if err != nil {
		return nil, fmt.Errorf("list processes: %w", err)
	}
	out := make([]Process, 0, len(all))
	for i := range all {
		if all[i].Proc.P_pid > 0 {
			out = append(out, fromKinfo(&all[i]))
		}
	}
	return out, nil
}

func lookup(pid int) (Process, bool) {
	info, err := unix.SysctlKinfoProc("kern.proc.pid", pid)
	if err != nil || info == nil || int(info.Proc.P_pid) != pid {
		return Process{}, false
	}
	return fromKinfo(info), true
}

func fromKinfo(info *unix.KinfoProc) Process {
	pid := int(info.Proc.P_pid)
	start := info.Proc.P_starttime
	process := Process{
		PID:     pid,
		PPID:    int(info.Eproc.Ppid),
		PGID:    int(info.Eproc.Pgid),
		UID:     int(info.Eproc.Ucred.Uid),
		Start:   strconv.FormatInt(int64(start.Sec), 10) + "." + strconv.FormatInt(int64(start.Usec), 10),
		Started: time.Unix(int64(start.Sec), int64(start.Usec)*1000),
		Zombie:  info.Proc.P_stat == darwinZombie,
	}
	process.Args, _, _ = procArgs(pid)
	return process
}

// environ reads no environment at all as hidden: the kernel leaves it out of
// kern.procargs2 for a code-signing restricted process while System Integrity
// Protection is on, and a process started with none carries nothing to read
// either way.
func environ(pid int) ([]string, error) {
	_, env, err := procArgs(pid)
	if err == nil && len(env) == 0 {
		return nil, ErrEnvironmentHidden
	}
	return env, err
}

// procArgs reads kern.procargs2: argc, the executable path, padding NULs,
// argc arguments, then the environment up to an empty entry.
func procArgs(pid int) (args, env []string, err error) {
	raw, err := unix.SysctlRaw("kern.procargs2", pid)
	if err != nil {
		return nil, nil, err
	}
	if len(raw) < 4 {
		return nil, nil, errors.New("kern.procargs2: short read")
	}
	argc := int(binary.LittleEndian.Uint32(raw))
	fields := bytes.Split(raw[4:], []byte{0})
	index := 1
	for index < len(fields) && len(fields[index]) == 0 {
		index++
	}
	for ; index < len(fields) && len(args) < argc; index++ {
		args = append(args, string(fields[index]))
	}
	for ; index < len(fields) && len(fields[index]) > 0; index++ {
		env = append(env, string(fields[index]))
	}
	return args, env, nil
}
