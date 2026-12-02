package codexsurface

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/tidwall/gjson"
	"github.com/zm2231/agenthail/internal/proctable"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/testkit"
)

func TestStoppingARealCodexThreadEndsItsBackgroundTerminal(t *testing.T) {
	pidFile := filepath.Join(t.TempDir(), "pid")
	realManagedCodexWith(t, backgroundShellModel{command: "echo $$ > " + pidFile + "; exec sleep 600"})
	ctx := context.Background()
	codex := isolatedManagedRuntime(t)
	owner, err := codex.dialManaged(ctx)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { owner.Close() })
	started, err := owner.Request(ctx, "thread/start", map[string]any{"cwd": t.TempDir(), "sandbox": "danger-full-access", "approvalPolicy": "never"}, codexAppServerWait)
	if err != nil {
		t.Fatal(err)
	}
	threadID := gjson.Get(codexJSON(started), "result.thread.id").String()
	realTurn(t, owner, threadID, "start a sleep in the background")

	var pid int
	testkit.Eventually(t, "the background terminal to write its pid", 10*time.Second, func() bool {
		data, err := os.ReadFile(pidFile)
		pid, _ = strconv.Atoi(strings.TrimSpace(string(data)))
		return err == nil && pid > 0
	})
	t.Cleanup(func() {
		if t.Failed() && processRunning(pid) {
			_ = syscall.Kill(pid, syscall.SIGKILL)
		}
	})
	if !processRunning(pid) {
		t.Fatalf("background terminal %d is not running before the stop", pid)
	}

	run, err := codex.StopRun(ctx, &surface.Session{ID: threadID})
	if err != nil {
		t.Fatal(err)
	}
	if !run.Stopped {
		t.Fatalf("run=%+v, want the background terminal reported stopped", run)
	}
	testkit.Eventually(t, "the background terminal to exit after the stop", 10*time.Second, func() bool {
		return !processRunning(pid)
	})
}

// processRunning counts a zombie as ended: a process whose parent exited
// stays one until whatever adopted it reaps it.
func processRunning(pid int) bool {
	process, ok := proctable.Lookup(pid)
	return ok && !process.Zombie
}

func TestArchivingARealCodexThreadEndsWhatItsCommandDetachedAfterTheAppServerRestarted(t *testing.T) {
	pidFile := filepath.Join(t.TempDir(), "pids")
	restart := realManagedCodexWith(t, backgroundShellModel{command: fmt.Sprintf("'%s' %s '%s'", os.Args[0], leftoverDetachMode, pidFile)})
	ctx := context.Background()
	codex := isolatedManagedRuntime(t)
	owner, err := codex.dialManaged(ctx)
	if err != nil {
		t.Fatal(err)
	}
	started, err := owner.Request(ctx, "thread/start", map[string]any{"cwd": t.TempDir(), "sandbox": "danger-full-access", "approvalPolicy": "never"}, codexAppServerWait)
	if err != nil {
		t.Fatal(err)
	}
	threadID := gjson.Get(codexJSON(started), "result.thread.id").String()
	realTurn(t, owner, threadID, "start a sleep that outlives the turn")
	owner.Close()

	var leader, mine, bystander int
	testkit.Eventually(t, "the detached command to write its pids", 10*time.Second, func() bool {
		data, _ := os.ReadFile(pidFile)
		_, err := fmt.Sscan(string(data), &leader, &mine, &bystander)
		return err == nil
	})
	t.Cleanup(func() { _ = syscall.Kill(-leader, syscall.SIGKILL) })
	restart()
	if !processRunning(leader) || !processRunning(mine) {
		t.Fatalf("detached command %d or its sleep %d did not outlive the app-server restart", leader, mine)
	}

	run, err := codex.StopRun(ctx, &surface.Session{ID: threadID})
	if err != nil {
		t.Fatal(err)
	}
	if !run.Stopped || run.Leftovers == nil || run.Leftovers.Ended != 2 || strings.Contains(run.Leftovers.Problem, "did not end") {
		t.Fatalf("run=%+v leftovers=%+v, want the detached command and its sleep ended", run, run.Leftovers)
	}
	commands := run.Leftovers.Commands
	if len(commands) != 2 || !strings.Contains(commands[0], leftoverGroupMode) || !strings.Contains(commands[1], leftoverSleepMode) {
		t.Fatalf("commands=%q, want the detached command first, then its sleep", commands)
	}
	if want := "ended 2 processes this session left running: " + strings.Join(commands, ", "); !strings.HasPrefix(run.Leftovers.Summary, want) {
		t.Fatalf("summary=%q, want it to start %q", run.Leftovers.Summary, want)
	}
	if processRunning(leader) || processRunning(mine) {
		t.Fatalf("detached command %d or its sleep %d still runs after the archive", leader, mine)
	}
	if !processRunning(bystander) {
		t.Fatalf("sleep %d, started without the thread's id, was ended", bystander)
	}
}
