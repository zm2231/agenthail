package claudepeer

import (
	"errors"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
)

func listenOwned(path string) (net.Listener, error) {
	if _, err := os.Lstat(path); err == nil {
		return nil, fmt.Errorf("path already exists: %s", path)
	} else if !os.IsNotExist(err) {
		return nil, err
	}
	ln, err := net.Listen("unix", path)
	if err != nil {
		return nil, err
	}
	if err := os.Chmod(path, 0600); err != nil {
		ln.Close()
		os.Remove(path)
		return nil, err
	}
	if unixListener, ok := ln.(*net.UnixListener); ok {
		unixListener.SetUnlinkOnClose(false)
	}
	return ln, nil
}

func ownedByCurrentUser(info os.FileInfo) bool {
	stat, ok := info.Sys().(*syscall.Stat_t)
	return ok && stat.Uid == uint32(os.Getuid())
}

func socketIdentity(path string) (uint64, uint64, error) {
	info, err := os.Lstat(path)
	if err != nil {
		return 0, 0, err
	}
	stat, ok := info.Sys().(*syscall.Stat_t)
	if !ok || info.Mode()&os.ModeSocket == 0 {
		return 0, 0, fmt.Errorf("not a Unix socket: %s", path)
	}
	return uint64(stat.Dev), uint64(stat.Ino), nil
}

func removeOwnedSocket(path string, device, inode uint64) {
	info, err := os.Lstat(path)
	if err != nil {
		return
	}
	stat, ok := info.Sys().(*syscall.Stat_t)
	if ok && info.Mode()&os.ModeSocket != 0 && ownedByCurrentUser(info) && uint64(stat.Dev) == device && uint64(stat.Ino) == inode {
		_ = os.Remove(path)
	}
}

// removeManifestSocket reports whether the manifest has nothing left at path
// that a later reconciliation could still prove its own and remove.
func removeManifestSocket(path string, device, inode uint64, owner int) bool {
	if device == 0 || inode == 0 {
		return true
	}
	info, err := os.Lstat(path)
	if os.IsNotExist(err) {
		return true
	}
	if err != nil {
		return false
	}
	stat, ok := info.Sys().(*syscall.Stat_t)
	if !ok || info.Mode()&os.ModeSocket == 0 || !ownedByCurrentUser(info) || uint64(stat.Dev) != device || uint64(stat.Ino) != inode {
		return true
	}
	if !SocketIsStale(path, owner) {
		return false
	}
	removeErr := os.Remove(path)
	return removeErr == nil || os.IsNotExist(removeErr)
}

var dialSocket = func(path string) (net.Conn, error) {
	return net.DialTimeout("unix", path, 200*time.Millisecond)
}

// SocketIsStale reports whether the socket at path is left over from owner,
// the process that made it and whose PID names it. A filesystem can hand a
// freed inode to the next socket made at the same path, so a matching device
// and inode do not prove a socket is stale, and macOS refuses a connection to
// a live listener whose queue is full just as it does when nothing listens. A
// socket is stale only when no process holds the owner's PID and a connection
// is refused; any other dial result keeps it.
func SocketIsStale(path string, owner int) bool {
	if owner <= 0 || processExists(owner) {
		return false
	}
	connection, err := dialSocket(path)
	if err == nil {
		connection.Close()
		return false
	}
	return errors.Is(err, syscall.ECONNREFUSED)
}

func validateNativeSender(home, socketDir, from string) error {
	if !strings.HasPrefix(from, "uds:") {
		return errors.New("sender is not a uds address")
	}
	socket := strings.TrimPrefix(from, "uds:")
	if err := validateTargetSocket(socketDir, socket); err != nil {
		return err
	}
	pid, ok := socketOwnerPID(socket)
	if !ok {
		return errors.New("sender socket has no valid owner pid")
	}
	_, record, found, err := nativeRecord(home, socket)
	if err != nil {
		return err
	}
	if !found {
		return errors.New("sender has no current native Claude record")
	}
	if record.Agenthail != "" {
		return errors.New("sender is not a current native Claude endpoint")
	}
	if record.PID != pid || record.ProcStart == "" || !nativeProcessMatches(pid, record.ProcStart) {
		return errors.New("sender native process identity is stale")
	}
	return nil
}

func validateRelaySocket(socketDir, path string) error {
	return validateTargetSocket(socketDir, path)
}

// SocketDirEnv names one directory that replaces every default Claude socket
// directory, so a daemon kept apart from a person's Claude sessions never
// reads or dials their sockets.
const SocketDirEnv = "AGENTHAIL_CLAUDE_SOCKET_DIR"

const defaultSocketDir = "/tmp/cc-socks"

func SocketDir() string {
	if dir := socketDirOverride(); dir != "" {
		return dir
	}
	return defaultSocketDir
}

func socketDirOverride() string {
	dir := strings.TrimSpace(os.Getenv(SocketDirEnv))
	if dir == "" {
		return ""
	}
	if abs, err := filepath.Abs(dir); err == nil {
		dir = abs
	}
	return dir
}

// Claude binds in cc-socks under XDG_RUNTIME_DIR, CLAUDE_CODE_TMPDIR or TMPDIR,
// or in /tmp/cc-socks-<uid> when that path is too long, all read from its own
// environment, which a daemon under systemd or launchd does not share. So a
// directory is Claude's by that name and by being private to this user.
func InClaudeSocketDir(dir string) bool {
	if override := socketDirOverride(); override != "" {
		return dir == override
	}
	if !filepath.IsAbs(dir) || filepath.Clean(dir) != dir {
		return false
	}
	if name := filepath.Base(dir); name != "cc-socks" && name != "cc-socks-"+strconv.Itoa(os.Getuid()) {
		return false
	}
	info, err := os.Lstat(dir)
	return err == nil && info.IsDir() && info.Mode().Perm()&0o022 == 0 && ownedByCurrentUser(info)
}

// Claude binds <pid>-<8 hex>.sock when another PID namespace holds <pid>.sock.
func socketOwnerPID(path string) (int, bool) {
	name, ok := strings.CutSuffix(filepath.Base(path), ".sock")
	if !ok {
		return 0, false
	}
	if head, suffix, found := strings.Cut(name, "-"); found {
		if len(suffix) != 8 || strings.Trim(suffix, "0123456789abcdef") != "" {
			return 0, false
		}
		name = head
	}
	pid, err := strconv.Atoi(name)
	if err != nil || pid <= 0 || strconv.Itoa(pid) != name {
		return 0, false
	}
	return pid, true
}

func ClaudeSocket(path string, pid int) bool {
	owner, ok := socketOwnerPID(path)
	return ok && owner == pid && filepath.Clean(path) == path && InClaudeSocketDir(filepath.Dir(path))
}

func validateTargetSocket(dir, target string) error {
	if dir == "" {
		dir = SocketDir()
	}
	cleanDir, _ := filepath.Abs(dir)
	cleanTarget, _ := filepath.Abs(target)
	targetDir := filepath.Dir(cleanTarget)
	if (targetDir != cleanDir && !InClaudeSocketDir(targetDir)) || !strings.HasSuffix(filepath.Base(cleanTarget), ".sock") {
		return surface.DeliveryTerminal(errors.New("target socket is outside the Claude socket namespace"), surface.DeliveryInvalidRequest)
	}
	st, err := os.Lstat(cleanTarget)
	if err != nil {
		return surface.DeliveryUnavailable(err)
	}
	if st.Mode()&os.ModeSymlink != 0 || st.Mode()&os.ModeSocket == 0 {
		return surface.DeliveryTerminal(errors.New("target is not a socket"), surface.DeliveryInvalidRequest)
	}
	pid, ok := socketOwnerPID(cleanTarget)
	if !ok {
		return surface.DeliveryTerminal(errors.New("target socket has no valid owner pid"), surface.DeliveryInvalidRequest)
	}
	if err := syscall.Kill(pid, 0); err != nil && !errors.Is(err, syscall.EPERM) {
		return surface.DeliveryUnavailable(fmt.Errorf("target owner is not running: %w", err))
	}
	if stat, ok := st.Sys().(*syscall.Stat_t); ok && uint32(stat.Uid) != uint32(os.Getuid()) {
		return surface.DeliveryTerminal(errors.New("target socket is not owned by this user"), surface.DeliveryAccessDenied)
	}
	return nil
}
