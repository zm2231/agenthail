package claudepeer

import (
	"context"
	"net"
	"os"
	"path/filepath"
	"runtime"
	"strconv"
	"syscall"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/zm2231/agenthail/internal/surface"
)

func TestTheSocketDirOverrideReplacesEveryClaudeSocketDirectory(t *testing.T) {
	dir := t.TempDir()
	t.Setenv(SocketDirEnv, dir)
	t.Setenv("XDG_RUNTIME_DIR", t.TempDir())
	claudeDir := filepath.Join(t.TempDir(), "cc-socks")
	if err := os.Mkdir(claudeDir, 0700); err != nil {
		t.Fatal(err)
	}
	if !InClaudeSocketDir(dir) || InClaudeSocketDir(claudeDir) {
		t.Fatalf("with %s set, only %s is a Claude socket directory", SocketDirEnv, dir)
	}
	if got := SocketDir(); got != dir {
		t.Fatalf("socket dir=%s, want %s", got, dir)
	}
}

func TestWithTheSocketDirOverrideNothingDialsTheSharedClaudeSockets(t *testing.T) {
	// A unix socket path must stay under about 104 bytes, longer than most test temp directories allow.
	dir, err := os.MkdirTemp("/tmp", "ahs")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { os.RemoveAll(dir) })
	t.Setenv(SocketDirEnv, dir)
	if err := os.MkdirAll(defaultSocketDir, 0700); err != nil {
		t.Fatal(err)
	}
	shared := filepath.Join(defaultSocketDir, strconv.Itoa(os.Getpid())+".sock")
	if _, err := os.Lstat(shared); !os.IsNotExist(err) {
		t.Fatalf("test target socket already exists: %v", err)
	}
	listener, err := net.Listen("unix", shared)
	if err != nil {
		t.Fatal(err)
	}
	defer listener.Close()
	dialed := make(chan struct{}, 1)
	go func() {
		if conn, err := listener.Accept(); err == nil {
			conn.Close()
			dialed <- struct{}{}
		}
	}()
	sender := surface.Session{ID: "sender", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Name: "sender"}
	senderSocket := filepath.Join(SocketDir(), "agenthail-sender-"+uuid.NewString()[:8]+".sock")
	senderListener, err := net.Listen("unix", senderSocket)
	if err != nil {
		t.Fatal(err)
	}
	defer senderListener.Close()
	if _, err := SendNative(context.Background(), t.TempDir(), sender, senderSocket, shared, "", "hello"); err == nil {
		t.Fatal("a send to a socket in the shared Claude directory was accepted")
	}
	select {
	case <-dialed:
		t.Fatal("a send dialed a socket in the shared Claude directory")
	case <-time.After(300 * time.Millisecond):
	}
}

// macOS: the record names /tmp/cc-socks/<pid>.sock, /tmp links to /private/tmp,
// and cc-socks is 0700 with the wheel group, not the person's own.
func TestASocketUnderASymlinkedParentInAPrivateDirWithAnotherGroupIsClaudes(t *testing.T) {
	t.Setenv(SocketDirEnv, "")
	base, err := os.MkdirTemp("/tmp", "ahl")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { os.RemoveAll(base) })
	private := filepath.Join(base, "private")
	if err := os.Mkdir(private, 0755); err != nil {
		t.Fatal(err)
	}
	link := filepath.Join(base, "tmp")
	if err := os.Symlink(private, link); err != nil {
		t.Fatal(err)
	}
	dir := filepath.Join(private, "cc-socks")
	if err := os.Mkdir(dir, 0700); err != nil {
		t.Fatal(err)
	}
	foreignGroup := ownedByAnotherGroup(t, dir)
	if err := os.Chmod(dir, 0700); err != nil {
		t.Fatal(err)
	}
	pid := os.Getpid()
	socket := filepath.Join(link, "cc-socks", strconv.Itoa(pid)+".sock")
	listener, err := net.Listen("unix", socket)
	if err != nil {
		t.Fatal(err)
	}
	defer listener.Close()
	if !ClaudeSocket(socket, pid) {
		t.Fatalf("%s was refused", socket)
	}
	if err := validateTargetSocket(filepath.Join(base, "configured"), socket); err != nil {
		t.Fatalf("%s was refused as a target: %v", socket, err)
	}
	if !foreignGroup && runtime.GOOS == "darwin" {
		t.Fatal("a directory made under /private/tmp did not take the wheel group, so the macOS layout went untested")
	}
	if !foreignGroup {
		t.Skip("the symlinked private layout is accepted; this user belongs to no other group, so a foreign group went untested")
	}
}

func ownedByAnotherGroup(t *testing.T, dir string) bool {
	t.Helper()
	info, err := os.Lstat(dir)
	if err != nil {
		t.Fatal(err)
	}
	if int(info.Sys().(*syscall.Stat_t).Gid) != os.Getgid() {
		return true
	}
	groups, err := os.Getgroups()
	if err != nil {
		t.Fatal(err)
	}
	for _, gid := range groups {
		if gid != os.Getgid() && os.Chown(dir, -1, gid) == nil {
			return true
		}
	}
	return false
}
