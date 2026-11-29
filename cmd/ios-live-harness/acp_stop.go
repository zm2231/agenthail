package main

import (
	"context"
	"fmt"
	"os/exec"
	"strconv"
	"strings"
	"syscall"
	"time"

	"github.com/zm2231/agenthail/internal/acphost"
)

const acpStepWait = 5 * time.Second

// ACP hosts outlive their daemon and a draining one leaves the public socket,
// so they are found as `acp-host` processes whose working directory is in the root.
func (h *host) stopACPHosts() error {
	pids, err := acpHosts(h.root)
	if err != nil {
		return err
	}
	if len(pids) == 0 {
		return nil
	}
	ctx, cancel := context.WithTimeout(context.Background(), acpStepWait)
	_ = acphost.Client{Home: h.home}.Drain(ctx)
	cancel()
	for _, signal := range []syscall.Signal{0, syscall.SIGTERM, syscall.SIGKILL} {
		if signal != 0 {
			for _, pid := range pids {
				if isACPHost(pid, h.root) {
					_ = syscall.Kill(pid, signal)
				}
			}
		}
		if pids = waitACPHosts(pids, h.root, acpStepWait); len(pids) == 0 {
			return nil
		}
	}
	return fmt.Errorf("%s's ACP host processes %v were still running after SIGKILL", h.name, pids)
}

func waitACPHosts(pids []int, root string, within time.Duration) []int {
	deadline := time.Now().Add(within)
	for {
		var running []int
		for _, pid := range pids {
			if isACPHost(pid, root) {
				running = append(running, pid)
			}
		}
		if len(running) == 0 || time.Now().After(deadline) {
			return running
		}
		pids = running
		time.Sleep(50 * time.Millisecond)
	}
}

func acpHosts(root string) ([]int, error) {
	out, err := exec.Command("ps", "-A", "-o", "pid=", "-o", "args=").Output()
	if err != nil {
		return nil, fmt.Errorf("list processes: %w", err)
	}
	var pids []int
	for _, line := range strings.Split(string(out), "\n") {
		pid, args, ok := strings.Cut(strings.TrimSpace(line), " ")
		if !ok || !runsACPHost(args) {
			continue
		}
		if n, err := strconv.Atoi(pid); err == nil && inRoot(n, root) {
			pids = append(pids, n)
		}
	}
	return pids, nil
}

// Checked before every signal, so a reused PID is never signalled.
func isACPHost(pid int, root string) bool {
	out, err := exec.Command("ps", "-o", "args=", "-p", strconv.Itoa(pid)).Output()
	return err == nil && runsACPHost(strings.TrimSpace(string(out))) && inRoot(pid, root)
}

func runsACPHost(args string) bool {
	fields := strings.Fields(args)
	return len(fields) == 2 && fields[1] == "acp-host"
}

func inRoot(pid int, root string) bool {
	dir, err := processDir(pid)
	return err == nil && within(dir, root)
}
