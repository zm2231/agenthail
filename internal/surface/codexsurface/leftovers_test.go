package codexsurface

import (
	"context"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/proctable"
	"github.com/zm2231/agenthail/internal/testkit"
)

func TestOnlyProcessesActingForTheArchivedThreadAndOutsideEveryRuntimeAreLeftovers(t *testing.T) {
	const thread, self, uid = "01a2-thread", 100, 1000
	began := time.Date(2026, 12, 2, 12, 0, 0, 0, time.UTC)
	codexEnv := []string{"PATH=/bin", "CODEX_THREAD_ID=" + thread}
	processes := []proctable.Process{
		{PID: 1, Args: []string{"/sbin/init"}},
		{PID: 50, PPID: 1, UID: uid, Args: []string{"systemd", "--user"}},
		{PID: self, PPID: 50, UID: uid, Args: []string{"/opt/agenthail", "daemon-run"}},
		{PID: 101, PPID: self, UID: uid, Args: []string{"tmux"}},
		{PID: 200, PPID: 50, UID: uid, Args: []string{"/usr/bin/node", "/usr/bin/codex", "app-server", "--listen", "unix://"}},
		{PID: 201, PPID: 200, UID: uid, Args: []string{"bash", "-c", "make test"}},
		{PID: 300, PPID: 50, UID: uid, Args: []string{"node", "/opt/agenthail/claude-host/host.mjs"}},
		{PID: 301, PPID: 300, UID: uid, Args: []string{"claude"}},
		{PID: 400, PPID: 50, UID: uid, Args: []string{"node", "/x/browser-host/host.mjs"}},
		{PID: 500, PPID: 50, PGID: 500, UID: uid, Args: []string{"sh", "-c", "sleep 300"}},
		{PID: 501, PPID: 500, PGID: 500, UID: uid, Args: []string{"sleep", "300"}},
		{PID: 600, PPID: 50, UID: uid, Args: []string{"npm", "run", "dev"}},
		{PID: 700, PPID: 50, UID: uid, Args: []string{"/usr/bin/codex", "exec", "review"}},
		{PID: 800, PPID: 50, UID: uid, Args: []string{"claude-session-command"}},
		{PID: 900, PPID: 50, UID: 0, Args: []string{"sudo", "sleep"}},
		{PID: 950, PPID: 50, UID: uid, Zombie: true, Args: nil},
		{PID: 960, PPID: 50, UID: uid, Args: []string{"other-thread"}},
		{PID: 970, PPID: 50, UID: uid, Args: []string{"prefix-thread"}},
		{PID: 980, PPID: 50, UID: uid, Args: []string{"gpg-agent"}},
		{PID: 1001, PPID: 1, PGID: 1999, UID: uid, Started: began.Add(time.Minute), Args: []string{"/bin/sleep", "600"}},
		{PID: 1002, PPID: 1, PGID: 1002, UID: uid, Started: began.Add(time.Minute), Args: []string{"/usr/libexec/agent"}},
		{PID: 1003, PPID: 1, PGID: 1999, UID: uid, Started: began.Add(-time.Minute), Args: []string{"/bin/sleep", "601"}},
		{PID: 1004, PPID: 50, PGID: 1999, UID: uid, Started: began.Add(time.Minute), Args: []string{"/bin/zsh"}},
		{PID: 1005, PPID: 1, PGID: 1999, UID: uid, Started: began.Add(time.Minute), Args: []string{"/bin/sleep", "602"}},
		{PID: 1006, PPID: 1, PGID: 1999, UID: 0, Started: began.Add(time.Minute), Args: []string{"/bin/sleep", "603"}},
		{PID: 1007, PPID: 300, PGID: 1999, UID: uid, Started: began.Add(time.Minute), Args: []string{"/bin/sleep", "604"}},
		{PID: 1008, PPID: 1, PGID: 1999, UID: uid, Started: began.Add(time.Minute), Args: []string{"/bin/sleep", "605"}},
		{PID: 1010, PPID: 1, PGID: 1010, UID: uid, Started: began.Add(time.Minute), Args: []string{"sh", "-c", "sleep 606"}},
		{PID: 1011, PPID: 1010, PGID: 1010, UID: uid, Started: began.Add(time.Minute), Args: []string{"sleep", "606"}},
		{PID: 1040, PPID: 50, PGID: 1040, UID: uid, Started: began.Add(time.Minute), Args: []string{"-zsh"}},
		{PID: 1041, PPID: 1040, PGID: 1040, UID: uid, Started: began.Add(time.Minute), Args: []string{"sleep", "607"}},
		{PID: 1042, PPID: 1, PGID: 1040, UID: uid, Started: began.Add(time.Minute), Args: []string{"sleep", "608"}},
	}
	environments := map[int][]string{
		self: codexEnv, 101: codexEnv, 200: codexEnv, 201: codexEnv, 300: codexEnv, 301: codexEnv, 400: codexEnv,
		500: codexEnv, 501: codexEnv, 600: codexEnv, 700: codexEnv, 900: codexEnv, 950: codexEnv,
		800: {"CLAUDE_CODE_SESSION_ID=c1", "CODEX_THREAD_ID=" + thread},
		960: {"CODEX_THREAD_ID=01a2-other"},
		970: {"CODEX_THREAD_ID=" + thread + "-fork"},
	}
	environ := func(pid int) ([]string, error) {
		if env, ok := environments[pid]; ok {
			return env, nil
		}
		if pid > 1000 {
			return nil, proctable.ErrEnvironmentHidden
		}
		return nil, fs.ErrPermission
	}
	cwds := map[int]string{1002: "/", 1004: "/work/repo/sub", 1005: "/work/repo-other"}
	cwd := func(pid int) (string, error) {
		if pid == 1008 {
			return "", fs.ErrPermission
		}
		if dir, ok := cwds[pid]; ok {
			return dir, nil
		}
		return "/work/repo", nil
	}
	source := processSource{uid: uid, environ: environ, cwd: cwd}
	table := newProcessTable(processes, self)
	targets, unchecked := table.leftovers(source, thread, began, "/work/repo")
	if got, want := pids(targets), []int{500, 501, 600}; !slices.Equal(got, want) {
		t.Fatalf("leftovers=%v, want %v", got, want)
	}
	if got, want := pids(unchecked), []int{1001, 1004, 1010, 1011, 1042}; !slices.Equal(got, want) {
		t.Fatalf("unchecked=%v, want %v", got, want)
	}
	if _, unchecked := table.leftovers(source, thread, began, ""); len(unchecked) != 0 {
		t.Fatalf("unchecked=%v for a thread whose folder is unknown, want none", pids(unchecked))
	}
}

// threadStartingNow is a thread id whose UUIDv7 time is now, so a scan for
// it passes over unchecked processes that started earlier.
func threadStartingNow() string {
	millis := time.Now().UnixMilli()
	return fmt.Sprintf("%08x-%04x-7%03x-8%03x-%012x", millis>>16, millis&0xffff, os.Getpid()&0xfff, time.Now().Nanosecond()&0xfff, time.Now().UnixNano()&0xffffffffffff)
}

// detach runs command from a shell that exits at once, in a session of its
// own, so launchd or init adopts it, as when an agent's command backgrounds
// it.
func detach(t *testing.T, threadID string, command ...string) int {
	t.Helper()
	return detachIn(t, "", threadID, command...)
}

func detachIn(t *testing.T, dir, threadID string, command ...string) int {
	t.Helper()
	pidFile := filepath.Join(t.TempDir(), "pid")
	shell := exec.Command("/bin/sh", append([]string{"-c", `"$0" "$@" >/dev/null 2>&1 & echo $! > ` + pidFile}, command...)...)
	shell.Env = []string{"PATH=/usr/bin:/bin", "CODEX_THREAD_ID=" + threadID}
	shell.Dir = dir
	shell.SysProcAttr = &syscall.SysProcAttr{Setsid: true}
	if err := shell.Run(); err != nil {
		t.Fatal(err)
	}
	data, err := os.ReadFile(pidFile)
	pid, _ := strconv.Atoi(strings.TrimSpace(string(data)))
	if err != nil || pid <= 0 {
		t.Fatalf("detached pid %q: %v", data, err)
	}
	t.Cleanup(func() { _ = syscall.Kill(pid, syscall.SIGKILL) })
	return pid
}

const (
	leftoverSleepMode  = "leftover-sleep"
	leftoverGroupMode  = "leftover-group"
	leftoverDetachMode = "leftover-detach"
	leftoverSetsidMode = "leftover-setsid"
)

// runLeftoverHelper runs the test binary as a detached process for the scan
// tests: a sleep, a group leader with one sleep that keeps the thread and one
// that does not, or a command that starts that leader in a session of its own
// and returns. Apple signs none of them, so macOS shows their environment.
// It can also take a session of its own and exec another program, as setsid
// does.
func runLeftoverHelper(args []string) bool {
	if len(args) < 2 {
		return false
	}
	switch args[0] {
	case leftoverSleepMode:
		seconds, _ := strconv.Atoi(args[1])
		time.Sleep(time.Duration(seconds) * time.Second)
	case leftoverGroupMode:
		_ = syscall.Setpgid(0, 0)
		mine := leftoverHelper(leftoverSleepMode, "619")
		bystander := leftoverHelper(leftoverSleepMode, "620")
		bystander.Env = slices.DeleteFunc(os.Environ(), func(entry string) bool { return strings.HasPrefix(entry, "CODEX_THREAD_ID=") })
		if mine.Start() != nil || bystander.Start() != nil {
			os.Exit(1)
		}
		_ = os.WriteFile(args[1], fmt.Appendf(nil, "%d %d %d", os.Getpid(), mine.Process.Pid, bystander.Process.Pid), 0o600)
		_ = mine.Wait()
		_ = bystander.Wait()
	case leftoverSetsidMode:
		_, _ = syscall.Setsid()
		_ = syscall.Exec(args[1], args[1:], os.Environ())
		os.Exit(1)
	case leftoverDetachMode:
		leader := leftoverHelper(leftoverGroupMode, args[1])
		leader.SysProcAttr = &syscall.SysProcAttr{Setsid: true}
		if leader.Start() != nil {
			os.Exit(1)
		}
	default:
		return false
	}
	return true
}

// leftoverHelper names the test binary "leftover" in its arguments, so its
// command lines stay short enough to tell apart in a report.
func leftoverHelper(args ...string) *exec.Cmd {
	path, _ := os.Executable()
	return &exec.Cmd{Path: path, Args: append([]string{"leftover"}, args...)}
}

func TestTheArchiveScanEndsADetachedProcessThatActsForTheThreadAndLeavesAnotherThreads(t *testing.T) {
	thread := threadStartingNow()
	mine := detach(t, thread, os.Args[0], leftoverSleepMode, "617")
	other := detach(t, thread+"-other", os.Args[0], leftoverSleepMode, "618")
	testkit.Eventually(t, "the detached sleep to read as its own process", 5*time.Second, func() bool {
		env, err := proctable.Environ(mine)
		return err == nil && slices.Contains(env, "CODEX_THREAD_ID="+thread)
	})

	report := localProcesses().endLeftovers(context.Background(), thread, "")
	if report == nil || report.Ended != 1 || len(report.Commands) != 1 || !strings.HasPrefix(report.Commands[0], os.Args[0][:min(len(os.Args[0]), 40)]) {
		t.Fatalf("report=%+v, want the one detached sleep ended", report)
	}
	if !strings.HasPrefix(report.Summary, "ended 1 process this session left running: ") || strings.Contains(report.Problem, "did not end") {
		t.Fatalf("summary=%q problem=%q", report.Summary, report.Problem)
	}
	if processRunning(mine) {
		t.Fatalf("detached process %d still runs", mine)
	}
	if !processRunning(other) {
		t.Fatalf("another thread's process %d was ended", other)
	}
}

func TestTheArchiveScanLeavesAProcessThatSharesALeftoversGroupButActsForNoThread(t *testing.T) {
	thread := threadStartingNow()
	pidFile := filepath.Join(t.TempDir(), "pids")
	detach(t, thread, os.Args[0], leftoverGroupMode, pidFile)
	var leader, mine, bystander int
	testkit.Eventually(t, "the group's sleeps to start", 5*time.Second, func() bool {
		data, _ := os.ReadFile(pidFile)
		_, err := fmt.Sscan(string(data), &leader, &mine, &bystander)
		return err == nil
	})
	t.Cleanup(func() { _ = syscall.Kill(-leader, syscall.SIGKILL) })

	report := localProcesses().endLeftovers(context.Background(), thread, "")
	if report == nil || report.Ended != 2 || strings.Contains(report.Problem, "did not end") {
		t.Fatalf("report=%+v, want the group's leader and its sleep ended", report)
	}
	if processRunning(leader) || processRunning(mine) {
		t.Fatalf("the thread's leader %d or sleep %d still runs", leader, mine)
	}
	if !processRunning(bystander) {
		t.Fatalf("sleep %d, in the group but acting for no thread, was ended", bystander)
	}
}

func TestTheArchiveScanNamesADetachedMacOSProgramWhoseEnvironmentIsHiddenAndLeavesItRunning(t *testing.T) {
	if runtime.GOOS != "darwin" {
		t.Skip("only macOS hides the environment of its own programs")
	}
	thread := threadStartingNow()
	folder := t.TempDir()
	sleep := detachIn(t, folder, thread, "/bin/sleep", "621")
	testkit.Eventually(t, "the detached sleep's environment to read as hidden", 5*time.Second, func() bool {
		_, err := proctable.Environ(sleep)
		return errors.Is(err, proctable.ErrEnvironmentHidden)
	})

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

func pids(processes []proctable.Process) []int {
	var out []int
	for _, process := range processes {
		out = append(out, process.PID)
	}
	return out
}

func TestALeftoverThatExecsIntoAProcessActingForNoThreadIsNotSignalled(t *testing.T) {
	const thread = "01a2-thread"
	processes := []proctable.Process{
		{PID: 10, PGID: 10, Start: "a", Args: []string{"sh", "-c", "job"}},
		{PID: 11, PPID: 10, PGID: 10, Start: "b", Args: []string{"sleep", "300"}},
		{PID: 20, PGID: 20, Start: "c", Args: []string{"npm", "run", "dev"}},
	}
	mine := []string{"CODEX_THREAD_ID=" + thread}
	environments := map[int][]string{10: mine, 11: mine, 20: mine}
	var kills []int
	source := processSource{
		list: func() ([]proctable.Process, error) { return processes, nil },
		lookup: func(pid int) (proctable.Process, bool) {
			for _, process := range processes {
				if process.PID == pid {
					return process, true
				}
			}
			return proctable.Process{}, false
		},
		environ: func(pid int) ([]string, error) { return environments[pid], nil },
		kill: func(pid int, _ syscall.Signal) error {
			kills = append(kills, pid)
			return nil
		},
	}

	source.signal(processes, thread, syscall.SIGTERM)
	if want := []int{-10, -20}; !slices.Equal(kills, want) {
		t.Fatalf("kills=%v, want each whole group of leftovers signalled", kills)
	}

	kills = nil
	environments[11] = []string{"PATH=/bin"}
	environments[20] = []string{"CODEX_THREAD_ID=01a2-other"}
	source.signal(processes, thread, syscall.SIGTERM)
	if want := []int{10}; !slices.Equal(kills, want) {
		t.Fatalf("kills=%v, want only the shell that still acts for the thread, signalled alone", kills)
	}

	kills = nil
	group := append(processes[:2:2], proctable.Process{PID: 12, PPID: 10, PGID: 10, Start: "d", Args: []string{"tail", "-f"}})
	source.list = func() ([]proctable.Process, error) { return group, nil }
	environments[11] = mine
	reads := 0
	source.environ = func(pid int) ([]string, error) {
		if pid == 11 {
			reads++
			if reads > 1 {
				return []string{"PATH=/bin"}, nil
			}
		}
		return environments[pid], nil
	}
	source.signal(group[:2], thread, syscall.SIGTERM)
	if want := []int{10}; !slices.Equal(kills, want) {
		t.Fatalf("kills=%v, want the sleep that left the thread after the group check left alone", kills)
	}
}

func TestTheArchiveScanNamesADetachedMacOSShellThatLeadsItsOwnSessionAndLeavesItRunning(t *testing.T) {
	if runtime.GOOS != "darwin" {
		t.Skip("only macOS hides the environment of its own programs")
	}
	thread := threadStartingNow()
	folder := t.TempDir()
	shell := detachIn(t, folder, thread, os.Args[0], leftoverSetsidMode, "/bin/sh", "-c", "sleep 622; :")
	t.Cleanup(func() { _ = syscall.Kill(-shell, syscall.SIGKILL) })
	var sleep int
	testkit.Eventually(t, "the session's shell to hide its environment and start its sleep", 5*time.Second, func() bool {
		if _, err := proctable.Environ(shell); !errors.Is(err, proctable.ErrEnvironmentHidden) {
			return false
		}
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
