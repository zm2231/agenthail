package proctable

import (
	"bytes"
	"fmt"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
)

func list() ([]Process, error) {
	entries, err := os.ReadDir("/proc")
	if err != nil {
		return nil, fmt.Errorf("list processes: %w", err)
	}
	var out []Process
	for _, entry := range entries {
		pid, err := strconv.Atoi(entry.Name())
		if err != nil {
			continue
		}
		if process, ok := lookup(pid); ok {
			out = append(out, process)
		}
	}
	return out, nil
}

func lookup(pid int) (Process, bool) {
	dir := filepath.Join("/proc", strconv.Itoa(pid))
	info, err := os.Stat(dir)
	if err != nil {
		return Process{}, false
	}
	stat, err := os.ReadFile(filepath.Join(dir, "stat"))
	if err != nil {
		return Process{}, false
	}
	process, ok := parseStat(pid, string(stat))
	if !ok {
		return Process{}, false
	}
	if owner, ok := info.Sys().(*syscall.Stat_t); ok {
		process.UID = int(owner.Uid)
	}
	cmdline, _ := os.ReadFile(filepath.Join(dir, "cmdline"))
	if trimmed := strings.TrimRight(string(cmdline), "\x00"); trimmed != "" {
		process.Args = strings.Split(trimmed, "\x00")
	}
	return process, true
}

// parseStat reads /proc/<pid>/stat, whose command name may hold spaces and
// parentheses, so its fields are counted from the last ')'.
func parseStat(pid int, stat string) (Process, bool) {
	end := strings.LastIndexByte(stat, ')')
	if end < 0 {
		return Process{}, false
	}
	fields := strings.Fields(stat[end+1:])
	if len(fields) < 20 {
		return Process{}, false
	}
	ppid, errParent := strconv.Atoi(fields[1])
	pgid, errGroup := strconv.Atoi(fields[2])
	if errParent != nil || errGroup != nil {
		return Process{}, false
	}
	return Process{PID: pid, PPID: ppid, PGID: pgid, Start: fields[19], Zombie: fields[0] == "Z" || fields[0] == "X"}, true
}

func environ(pid int) ([]string, error) {
	raw, err := os.ReadFile(filepath.Join("/proc", strconv.Itoa(pid), "environ"))
	if err != nil {
		return nil, err
	}
	var out []string
	for _, entry := range bytes.Split(raw, []byte{0}) {
		if len(entry) > 0 {
			out = append(out, string(entry))
		}
	}
	return out, nil
}
