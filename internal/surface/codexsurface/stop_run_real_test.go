package codexsurface

import (
	"context"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/tidwall/gjson"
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

func processRunning(pid int) bool {
	return syscall.Kill(pid, 0) != syscall.ESRCH
}
