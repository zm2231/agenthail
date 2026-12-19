package claudehost

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"time"

	"github.com/zm2231/agenthail/internal/hostowner"
	"github.com/zm2231/agenthail/internal/poll"
)

// retireProtocol is the first protocol whose hosts retire when drained:
// they give up the socket and lock at once and keep serving their sessions
// elsewhere. A host of an earlier protocol is stopped instead.
const retireProtocol = 2

const (
	startTimeout = 15 * time.Second
	maxLogBytes  = 4 << 20
)

type Launch struct {
	Node    string
	Script  string
	Claude  string
	Version string
	Env     []string
	// Agenthail is the agenthail binary the host runs as each session's
	// session-context hook; without it sessions are not told who they are.
	Agenthail string
}

// Manager starts the host for the daemon. Only the daemon calls Ensure;
// every other process reaches the host through a Client.
type Manager struct {
	Home       string
	Launch     func() (Launch, error)
	OwnerGrace time.Duration
	mu         sync.Mutex
}

func (m *Manager) Client() Client { return NewClient(m.Home) }

func (m *Manager) stateDir() string { return StateDir(m.Home) }

// LogPath is the host's stdout and stderr.
func (m *Manager) LogPath() string { return filepath.Join(m.stateDir(), "host.log") }

// StateDir holds the host's lock, log and state.json, the record of the Claude
// processes it started, which outlives the host.
func StateDir(home string) string { return filepath.Join(home, ".agenthail", "claude-host") }

// Ensure returns a client for a running host of this build, starting one
// only when none answers. The host lock decides who starts it: the daemon
// takes it and hands it to the host, which holds it until it exits or
// retires, so a second daemon or a restarted one attaches to the running
// host. A daemon that finds the lock taken keeps trying it, so it starts the
// host itself if the holder exits before its host answers. A host of another
// version is retired first and this build's host started in its place.
func (m *Manager) Ensure(ctx context.Context) (Client, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	launch, err := m.Launch()
	if err != nil {
		return Client{}, err
	}
	if err := os.MkdirAll(m.stateDir(), 0700); err != nil {
		return Client{}, err
	}
	ready, err := m.ensure(ctx, launch)
	if !errors.Is(err, errUnanswered) {
		return ready, err
	}
	pid, err := m.replaceUnanswered(ctx)
	if err != nil {
		return Client{}, err
	}
	ready, err = m.ensure(ctx, launch)
	if err != nil {
		return Client{}, fmt.Errorf("replaced the Claude host (pid %d) that stopped answering: %w", pid, err)
	}
	return ready, nil
}

func (m *Manager) ensure(ctx context.Context, launch Launch) (Client, error) {
	client := m.Client()
	ctx, cancel := context.WithTimeout(ctx, startTimeout)
	defer cancel()
	var ready Client
	lockHeld := false
	var silentSince time.Time
	silent := func() (bool, error) {
		if silentSince.IsZero() {
			silentSince = time.Now()
		}
		if time.Since(silentSince) >= unansweredAfter {
			return false, errUnanswered
		}
		return false, nil
	}
	err := poll.Until(ctx, 50*time.Millisecond, func() (bool, error) {
		since := silentSince
		if since.IsZero() {
			since = time.Now()
		}
		attempt, stop := context.WithDeadline(ctx, since.Add(unansweredAfter))
		hello, err := client.Hello(attempt)
		stop()
		if unanswered(err) && ctx.Err() == nil {
			silentSince = since
			return silent()
		}
		silentSince = time.Time{}
		if err == nil {
			if current(hello, launch) {
				ready = client
				return true, nil
			}
			if err := retire(ctx, client, hello); err != nil {
				return false, err
			}
			return false, nil
		}
		if !errors.Is(err, ErrNotRunning) {
			return false, err
		}
		lock, err := m.lock()
		if err == nil {
			lockHeld = false
			started, err := m.start(ctx, client, launch, lock)
			ready = started
			return err == nil, err
		}
		if !errors.Is(err, syscall.EWOULDBLOCK) {
			return false, err
		}
		lockHeld = true
		lockTaken()
		if silentSince.IsZero() || time.Since(silentSince) < unansweredAfter {
			return silent()
		}
		if _, err := m.currentHost(ctx); err != nil {
			return false, nil
		}
		return silent()
	})
	if lockHeld && errors.Is(err, context.DeadlineExceeded) {
		return Client{}, fmt.Errorf("another process holds the Claude host lock, and no host answered within %s: %w", startTimeout, err)
	}
	return ready, err
}

// lockTaken runs each time Ensure finds the host lock held by another
// process; tests use it to release the lock only once Ensure has seen it held.
var lockTaken = func() {}

func (m *Manager) start(ctx context.Context, client Client, launch Launch, lock *os.File) (Client, error) {
	logged := m.logSize()
	pid, exited, err := m.spawn(launch, lock)
	if err != nil {
		return Client{}, err
	}
	hello, err := m.awaitHello(ctx, client, exited)
	if err != nil {
		return Client{}, fmt.Errorf("the Claude host %s this daemon started as pid %d did not answer: %w%s", launch.Version, pid, err, m.logSince(logged))
	}
	if !current(hello, launch) {
		return Client{}, fmt.Errorf("the started Claude host reports %s protocol %d, want %s protocol %d", hello.HostVersion, hello.Protocol, launch.Version, Protocol)
	}
	return client, nil
}

func current(hello Hello, launch Launch) bool {
	return hello.Protocol == Protocol && hello.HostVersion == launch.Version
}

// retire moves a host of another version out of the way. One that retires
// answers drain only after it has left the socket and released the lock, and
// keeps serving its sessions on a socket of its own until each one closes. An
// older host cannot do that and is stopped: the Claude processes it started
// run on until they exit, held from a new host meanwhile, and the next
// message after that resumes the conversation on this build's host.
func retire(ctx context.Context, client Client, hello Hello) error {
	if hello.Protocol >= retireProtocol {
		return client.Drain(ctx)
	}
	if hello.PID <= 0 {
		return fmt.Errorf("the Claude host %s protocol %d named no pid to stop", hello.HostVersion, hello.Protocol)
	}
	if err := syscall.Kill(hello.PID, syscall.SIGTERM); err != nil && !errors.Is(err, syscall.ESRCH) {
		return fmt.Errorf("stop the Claude host %s (pid %d): %w", hello.HostVersion, hello.PID, err)
	}
	err := poll.Until(ctx, 50*time.Millisecond, func() (bool, error) {
		attempt, stop := context.WithTimeout(ctx, time.Second)
		again, err := client.Hello(attempt)
		stop()
		if errors.Is(err, ErrNotRunning) || err == nil && again.PID != hello.PID {
			return true, nil
		}
		return false, nil
	})
	if err != nil {
		return fmt.Errorf("the Claude host %s (pid %d) did not stop: %w", hello.HostVersion, hello.PID, err)
	}
	return nil
}

func (m *Manager) lock() (*os.File, error) {
	file, err := os.OpenFile(filepath.Join(m.stateDir(), "lock"), os.O_CREATE|os.O_RDONLY, 0600)
	if err != nil {
		return nil, err
	}
	if err := syscall.Flock(int(file.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); err != nil {
		file.Close()
		return nil, err
	}
	return file, nil
}

// spawn starts the host in its own session so a daemon exit or a signal to
// the daemon's process group never reaches it, and passes the held lock as
// fd 3. The daemon's copy of the lock is closed once the host has it.
func (m *Manager) spawn(launch Launch, lock *os.File) (int, <-chan error, error) {
	defer lock.Close()
	logPath := m.LogPath()
	if info, err := os.Stat(logPath); err == nil && info.Size() > maxLogBytes {
		_ = os.Rename(logPath, logPath+".1")
	}
	logFile, err := os.OpenFile(logPath, os.O_CREATE|os.O_WRONLY|os.O_APPEND, 0600)
	if err != nil {
		return 0, nil, err
	}
	defer logFile.Close()
	cmd := exec.Command(launch.Node, launch.Script,
		"--socket", SocketPath(m.Home),
		"--state", m.stateDir(),
		"--claude", launch.Claude,
		"--version", launch.Version,
		"--owner-grace-ms", strconv.FormatInt(m.ownerGrace().Milliseconds(), 10))
	if launch.Agenthail != "" {
		cmd.Args = append(cmd.Args, "--agenthail", launch.Agenthail)
	}
	cmd.Env = launch.Env
	cmd.Dir = m.stateDir()
	cmd.Stdout = logFile
	cmd.Stderr = logFile
	cmd.ExtraFiles = []*os.File{lock}
	cmd.SysProcAttr = &syscall.SysProcAttr{Setsid: true}
	if err := cmd.Start(); err != nil {
		return 0, nil, fmt.Errorf("start the Claude host: %w", err)
	}
	exited := make(chan error, 1)
	go func() { exited <- cmd.Wait() }()
	return cmd.Process.Pid, exited, nil
}

func (m *Manager) ownerGrace() time.Duration {
	if m.OwnerGrace > 0 {
		return m.OwnerGrace
	}
	return hostowner.Grace
}

func (m *Manager) awaitHello(ctx context.Context, client Client, exited <-chan error) (Hello, error) {
	ctx, cancel := context.WithTimeout(ctx, startTimeout)
	defer cancel()
	var hello Hello
	err := poll.Until(ctx, 50*time.Millisecond, func() (bool, error) {
		attempt, stop := context.WithTimeout(ctx, time.Second)
		observed, err := client.Hello(attempt)
		stop()
		if err == nil {
			hello = observed
			return true, nil
		}
		select {
		case err := <-exited:
			return false, fmt.Errorf("the host exited: %v", err)
		default:
		}
		return false, nil
	})
	return hello, err
}

func (m *Manager) logSize() int64 {
	info, err := os.Stat(m.LogPath())
	if err != nil {
		return 0
	}
	return info.Size()
}

// logSince is the last whole lines the log gained after offset, which a host
// started then wrote, so an error never quotes a host that ran before it.
func (m *Manager) logSince(offset int64) string {
	data, err := os.ReadFile(m.LogPath())
	if err != nil {
		return ""
	}
	if int64(len(data)) >= offset {
		data = data[offset:]
	}
	if len(data) > 1024 {
		data = data[len(data)-1024:]
		if newline := bytes.IndexByte(data, '\n'); newline >= 0 {
			data = data[newline+1:]
		}
	}
	if text := strings.TrimSpace(string(data)); text != "" {
		return ": " + text
	}
	return ""
}
