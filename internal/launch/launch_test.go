package launch

import (
	"context"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/poll"
	"github.com/zm2231/agenthail/internal/proctable"
)

func startShell(t *testing.T, id, script string) Started {
	t.Helper()
	dir := t.TempDir()
	started, err := Start(Spec{ID: id, Argv: []string{"sh", "-c", script}, Cwd: dir, Env: os.Environ(), LogPath: filepath.Join(dir, id+".log")})
	if err != nil {
		t.Fatal(err)
	}
	go func() { _ = started.Cmd.Wait() }()
	t.Cleanup(func() { _ = syscall.Kill(-started.Group.PGID, syscall.SIGKILL) })
	return started
}

func waitForPIDFile(t *testing.T, path string) int {
	t.Helper()
	var pid int
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	if err := poll.Until(ctx, 20*time.Millisecond, func() (bool, error) {
		data, err := os.ReadFile(path)
		if err != nil {
			return false, nil
		}
		pid, err = strconv.Atoi(strings.TrimSpace(string(data)))
		return err == nil && pid > 0, nil
	}); err != nil {
		t.Fatalf("no pid in %s", path)
	}
	return pid
}

func alive(pid int) bool {
	process, ok := proctable.Lookup(pid)
	return ok && !process.Zombie
}

func TestStopEndsTheWholeGroupAndAProcessThatLeftIt(t *testing.T) {
	escapedPID := filepath.Join(t.TempDir(), "escaped")
	started := startShell(t, "run-group", "sleep 300 & setsid sh -c 'echo $$ > "+escapedPID+"; exec sleep 300' & wait")
	escaped := waitForPIDFile(t, escapedPID)
	t.Cleanup(func() { _ = syscall.Kill(escaped, syscall.SIGKILL) })
	if ok, err := started.Group.Alive(); err != nil || !ok {
		t.Fatalf("a running launch reads as gone: %v", err)
	}
	left, err := started.Group.Stop(context.Background(), 2*time.Second)
	if err != nil || len(left) > 0 {
		t.Fatalf("stop left %v: %v", left, err)
	}
	if ok, _ := started.Group.Alive(); ok {
		t.Fatal("the group still runs after stop")
	}
	if alive(escaped) {
		t.Fatal("a process that left the group with the launch's marker still runs")
	}
}

func TestStopKillsAProcessThatIgnoresSIGTERMAfterTheGrace(t *testing.T) {
	started := startShell(t, "run-stubborn", "trap '' TERM; while :; do sleep 0.05; done")
	begun := time.Now()
	left, err := started.Group.Stop(context.Background(), 300*time.Millisecond)
	if err != nil || len(left) > 0 {
		t.Fatalf("stop left %v: %v", left, err)
	}
	if time.Since(begun) < 300*time.Millisecond {
		t.Fatal("SIGKILL came before the grace ran out")
	}
}

func TestAGroupWhoseLeaderStartedLaterIsNeverSignalled(t *testing.T) {
	started := startShell(t, "run-reused", "sleep 300")
	stranger := started.Group
	stranger.Start = "1"
	if ok, err := stranger.Alive(); err != nil || ok {
		t.Fatalf("a group whose leader has another start time reads as the launch's: %v", err)
	}
	if left, err := stranger.Stop(context.Background(), 100*time.Millisecond); err != nil || len(left) > 0 {
		t.Fatalf("stop of someone else's group: left %v, %v", left, err)
	}
	if !alive(started.Group.PGID) {
		t.Fatal("a process with a reused pid was killed")
	}
}

func TestAGroupWhoseLeaderExitedIsKnownByItsMarker(t *testing.T) {
	childPID := filepath.Join(t.TempDir(), "child")
	started := startShell(t, "run-orphans", "sh -c 'echo $$ > "+childPID+"; exec sleep 300' & exit 0")
	child := waitForPIDFile(t, childPID)
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	_ = poll.Until(ctx, 20*time.Millisecond, func() (bool, error) { return !alive(started.Group.PGID), nil })
	if ok, err := started.Group.Alive(); err != nil || !ok {
		t.Fatalf("a group that outlived its leader reads as gone: %v", err)
	}
	if left, err := started.Group.Stop(context.Background(), 2*time.Second); err != nil || len(left) > 0 {
		t.Fatalf("stop left %v: %v", left, err)
	}
	if alive(child) {
		t.Fatal("the leaderless group still runs")
	}
}

func TestStartRunsInTheFolderWithTheGivenPathAndLogsOutput(t *testing.T) {
	dir := t.TempDir()
	bin := filepath.Join(dir, "bin")
	if err := os.Mkdir(bin, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(bin, "hello-tool"), []byte("#!/bin/sh\necho \"$PWD $PORT $"+MarkerVariable+"\"\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	env := append(os.Environ(), "PATH="+bin+":/usr/bin:/bin", "PORT=24001")
	log := filepath.Join(dir, "out.log")
	started, err := Start(Spec{ID: "run-hello", Argv: []string{"hello-tool"}, Cwd: dir, Env: env, LogPath: log})
	if err != nil {
		t.Fatal(err)
	}
	if err := started.Cmd.Wait(); err != nil {
		t.Fatal(err)
	}
	data, err := os.ReadFile(log)
	if err != nil {
		t.Fatal(err)
	}
	real, _ := filepath.EvalSymlinks(dir)
	if got := strings.TrimSpace(string(data)); got != real+" 24001 run-hello" && got != dir+" 24001 run-hello" {
		t.Fatalf("log = %q", got)
	}
}

func TestAllocatedPortsSkipHeldAndBusyPorts(t *testing.T) {
	ports, err := AllocatePorts(map[int]bool{PortFirst: true}, 2)
	if err != nil {
		t.Fatal(err)
	}
	if len(ports) != 2 || ports[0] == PortFirst || ports[0] == ports[1] || ports[0] < PortFirst || ports[1] > PortLast {
		t.Fatalf("ports = %v", ports)
	}
}
