package codexsurface

import (
	"bytes"
	"context"
	"errors"
	"os"
	"strings"
	"syscall"
	"testing"
	"time"

	"golang.org/x/sys/unix"

	"github.com/zm2231/agenthail/internal/proctable"
	"github.com/zm2231/agenthail/internal/testkit"
)

// awaitHiddenEnvironment waits for pid to run program and for its environment
// to read as hidden. macOS withholds the environment of a code-signing
// restricted program only while System Integrity Protection restricts
// debugging; where the kernel shows the thread's id in that program's
// kern.procargs2, nothing is hidden and the test is skipped.
func awaitHiddenEnvironment(t *testing.T, pid int, program, thread string) {
	t.Helper()
	shown := false
	testkit.Eventually(t, program+"'s environment to read as hidden", 5*time.Second, func() bool {
		process, ok := proctable.Lookup(pid)
		if !ok || len(process.Args) == 0 || process.Args[0] != program {
			return false
		}
		if raw, err := unix.SysctlRaw("kern.procargs2", pid); err == nil && bytes.Contains(raw, []byte("CODEX_THREAD_ID="+thread)) {
			shown = true
			return true
		}
		_, err := proctable.Environ(pid)
		return errors.Is(err, proctable.ErrEnvironmentHidden)
	})
	if shown {
		t.Skipf("this Mac shows the environment of %s (System Integrity Protection is off), so no environment is hidden", program)
	}
}

func TestTheArchiveScanNamesADetachedMacOSProgramWhoseEnvironmentIsHiddenAndLeavesItRunning(t *testing.T) {
	thread := threadStartingNow()
	folder := t.TempDir()
	sleep := detachIn(t, folder, thread, "/bin/sleep", "621")
	awaitHiddenEnvironment(t, sleep, "/bin/sleep", thread)

	if report := localProcesses().endLeftovers(context.Background(), thread, t.TempDir()); report != nil {
		t.Fatalf("report=%+v for another folder, want none", report)
	}
	report := localProcesses().endLeftovers(context.Background(), thread, folder)
	if report == nil || report.Ended != 0 || report.Unchecked != 1 || !strings.Contains(report.Summary, "may have been left running") || !strings.Contains(report.Summary, "/bin/sleep 621") {
		t.Fatalf("report=%+v, want the hidden sleep named as unchecked", report)
	}
	if !processRunning(sleep) {
		t.Fatalf("unchecked sleep %d was ended", sleep)
	}
}

func TestTheArchiveScanNamesADetachedMacOSShellThatLeadsItsOwnSessionAndLeavesItRunning(t *testing.T) {
	thread := threadStartingNow()
	folder := t.TempDir()
	shell := detachIn(t, folder, thread, os.Args[0], leftoverSetsidMode, "/bin/sh", "-c", "sleep 622; :")
	t.Cleanup(func() { _ = syscall.Kill(-shell, syscall.SIGKILL) })
	awaitHiddenEnvironment(t, shell, "/bin/sh", thread)
	var sleep int
	testkit.Eventually(t, "the session's shell to start its sleep", 5*time.Second, func() bool {
		all, _ := proctable.List()
		for _, process := range all {
			if process.PGID == shell && process.PID != shell {
				sleep = process.PID
			}
		}
		return sleep > 0
	})

	report := localProcesses().endLeftovers(context.Background(), thread, folder)
	if report == nil || report.Ended != 0 || report.Unchecked != 2 || !strings.Contains(report.Summary, "may have been left running") || !strings.Contains(report.Summary, "sleep 622; :") {
		t.Fatalf("report=%+v, want the session's shell and its sleep named as unchecked", report)
	}
	if !processRunning(shell) || !processRunning(sleep) {
		t.Fatalf("unchecked shell %d or sleep %d was ended", shell, sleep)
	}
}
