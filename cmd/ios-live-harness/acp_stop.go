package main

import (
	"context"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"strconv"
	"strings"
	"syscall"
	"time"

	"github.com/zm2231/agenthail/internal/acphost"
)

const (
	acpStepWait  = 5 * time.Second
	inspectLimit = 5 * time.Second
)

type acpState int

const (
	acpGone acpState = iota
	acpOurs
	acpUnknown
)

type acpProcess struct {
	pid  int
	proc *os.Process
}

// ACP hosts outlive their daemon and a draining one leaves the public socket, so they are found as processes.
func (h *host) stopACPHosts() error {
	hosts, err := findACPHosts(h.root)
	if err != nil {
		return err
	}
	if len(hosts) == 0 {
		return nil
	}
	ctx, cancel := context.WithTimeout(context.Background(), acpStepWait)
	_ = acphost.Client{Home: h.home}.Drain(ctx)
	cancel()
	for _, signal := range []syscall.Signal{0, syscall.SIGTERM, syscall.SIGKILL} {
		if signal != 0 {
			for _, p := range hosts {
				if acpStateOf(p, h.root) == acpOurs {
					_ = p.proc.Signal(signal)
				}
			}
		}
		if hosts = waitACPHosts(hosts, h.root, acpStepWait); len(hosts) == 0 {
			return nil
		}
	}
	pids := make([]int, len(hosts))
	for i, p := range hosts {
		pids[i] = p.pid
	}
	return fmt.Errorf("%s's ACP host processes %v were still running, or could not be read, after SIGKILL", h.name, pids)
}

func waitACPHosts(hosts []acpProcess, root string, within time.Duration) []acpProcess {
	deadline := time.Now().Add(within)
	for {
		var left []acpProcess
		for _, p := range hosts {
			if acpStateOf(p, root) != acpGone {
				left = append(left, p)
			}
		}
		if len(left) == 0 || time.Now().After(deadline) {
			return left
		}
		hosts = left
		time.Sleep(50 * time.Millisecond)
	}
}

// The handle is taken before the check, so on Linux a signal reaches the checked process even if its PID is reused.
func findACPHosts(root string) ([]acpProcess, error) {
	ctx, cancel := context.WithTimeout(context.Background(), inspectLimit)
	defer cancel()
	out, err := exec.CommandContext(ctx, "ps", "-U", strconv.Itoa(os.Getuid()), "-o", "pid=", "-o", "args=").Output()
	if err != nil {
		return nil, fmt.Errorf("list processes: %w", err)
	}
	var found []acpProcess
	for _, line := range strings.Split(string(out), "\n") {
		pid, args, ok := strings.Cut(strings.TrimSpace(line), " ")
		if !ok || !runsACPHost(args) {
			continue
		}
		n, err := strconv.Atoi(pid)
		if err != nil {
			continue
		}
		proc, err := os.FindProcess(n)
		if err != nil {
			continue
		}
		switch p := (acpProcess{pid: n, proc: proc}); acpStateOf(p, root) {
		case acpOurs:
			found = append(found, p)
		case acpUnknown:
			return nil, fmt.Errorf("read the working directory of acp-host process %d", n)
		}
	}
	return found, nil
}

// acpStateOf reports a process it cannot read as unknown, never as gone.
func acpStateOf(p acpProcess, root string) acpState {
	if err := p.proc.Signal(syscall.Signal(0)); errors.Is(err, os.ErrProcessDone) || errors.Is(err, syscall.ESRCH) {
		return acpGone
	}
	ctx, cancel := context.WithTimeout(context.Background(), inspectLimit)
	defer cancel()
	out, err := exec.CommandContext(ctx, "ps", "-o", "args=", "-p", strconv.Itoa(p.pid)).Output()
	args := strings.TrimSpace(string(out))
	if err != nil && args == "" {
		if alive := syscall.Kill(p.pid, 0); errors.Is(alive, syscall.ESRCH) {
			return acpGone
		}
		return acpUnknown
	}
	if !runsACPHost(args) {
		return acpGone
	}
	dir, err := processDir(p.pid)
	if err != nil {
		if alive := syscall.Kill(p.pid, 0); errors.Is(alive, syscall.ESRCH) {
			return acpGone
		}
		return acpUnknown
	}
	if !within(dir, root) {
		return acpGone
	}
	return acpOurs
}

func runsACPHost(args string) bool {
	return strings.HasSuffix(args, " acp-host")
}
