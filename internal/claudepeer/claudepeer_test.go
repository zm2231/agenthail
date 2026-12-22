package claudepeer

import (
	"bufio"
	"context"
	"encoding/json"
	"io"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/zm2231/agenthail/internal/agentcard"
	"github.com/zm2231/agenthail/internal/procstart"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/testkit"
)

func TestWorkerRegistersQueuesAndCleansUpOnParentEOF(t *testing.T) {
	t.Setenv("TZ", "America/New_York")
	home, regPath := shortTempDir(t, "cp-home-"), filepath.Join(t.TempDir(), "registry.db")
	socketDir := shortTempDir(t, "cp-socks-")
	s := surface.Session{ID: "operator", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Name: "peer", Cwd: "/tmp/project", Status: surface.StatusIdle}
	reg, err := registry.Open(regPath)
	if err != nil {
		t.Fatal(err)
	}
	defer reg.Close()
	if err := reg.RecordObservedSession(s); err != nil {
		t.Fatal(err)
	}
	writeDashboardPolicy(t, home, "steer")
	r, stop := startWorker(t, Config{Home: home, RegistryPath: regPath, Session: s, SocketDir: socketDir})
	var record sessionRecord
	data, err := os.ReadFile(filepath.Join(home, ".claude", "sessions", strconv.Itoa(r.PID)+".json"))
	if err != nil {
		t.Fatal(err)
	}
	if json.Unmarshal(data, &record) != nil || record.Agenthail == "" || record.PeerProtocol != 1 || record.MessagingSocketPath != r.SocketPath {
		t.Fatalf("bad record: %s", data)
	}
	if want := claudeProcStart(t, r.PID); record.ProcStart != want {
		t.Fatalf("record procStart=%q, want Claude's UTC identity %q", record.ProcStart, want)
	}
	sendFrames(t, r.SocketPath, frame{MsgV: 1, MsgID: uuid.New().String(), Type: "user", From: "uds:" + r.SocketPath, Message: mustJSON(messageBody{Role: "user", Content: "<cross-session-message from-session=\"source\">\nhello\n</cross-session-message>"})})
	if got := reg.QueueCount(s.ID); got != 1 {
		t.Fatalf("queue count=%d", got)
	}
	item, err := reg.QueueItem(1, nil)
	if err != nil || item.BusyDelivery != "" {
		t.Fatalf("worker queue mode=%q err=%v, want no per-message choice", item.BusyDelivery, err)
	}
	history, err := reg.ListHistory(10, s.ID)
	if err != nil || len(history) == 0 {
		t.Fatalf("history=%d err=%v", len(history), err)
	}
	stop()
	if _, err := os.Stat(filepath.Join(home, ".claude", "sessions", strconv.Itoa(r.PID)+".json")); !os.IsNotExist(err) {
		t.Fatalf("record remains: %v", err)
	}
	for _, path := range []string{r.SocketPath, r.ControlPath, WorkerManifestPath(home, "direct", r.PID)} {
		if _, err := os.Lstat(path); !os.IsNotExist(err) {
			t.Fatalf("worker artifact remains %s: %v", path, err)
		}
	}
}

func startWorker(t *testing.T, config Config) (Ready, func()) {
	t.Helper()
	parentR, parentW := io.Pipe()
	ready := make(chan Ready, 1)
	errs := make(chan error, 1)
	go func() {
		var r Ready
		errs <- RunWorker(context.Background(), config, parentR, readyWriter{&r, ready})
	}()
	var r Ready
	select {
	case r = <-ready:
	case err := <-errs:
		t.Fatalf("worker failed before ready: %v", err)
	case <-time.After(5 * time.Second):
		t.Fatal("worker did not become ready")
	}
	stopped := false
	stop := func() {
		if stopped {
			return
		}
		stopped = true
		_ = parentW.Close()
		if err := <-errs; err != nil {
			t.Errorf("worker exit: %v", err)
		}
		_ = parentR.Close()
	}
	t.Cleanup(stop)
	return r, stop
}

func sendFrames(t *testing.T, socket string, frames ...frame) {
	t.Helper()
	conn, err := net.Dial("unix", socket)
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	for _, f := range frames {
		data, _ := json.Marshal(f)
		if _, err := conn.Write(append(data, '\n')); err != nil {
			t.Fatal(err)
		}
	}
	_ = conn.(*net.UnixConn).CloseWrite()
	_, _ = io.ReadAll(conn)
}

func writeDashboardPolicy(t *testing.T, home, mode string) {
	t.Helper()
	if err := os.MkdirAll(filepath.Join(home, ".agenthail"), 0700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(home, ".agenthail", "dashboard.json"), []byte(`{"busyDelivery":"`+mode+`"}`), 0600); err != nil {
		t.Fatal(err)
	}
}

func claudeProcStart(t *testing.T, pid int) string {
	t.Helper()
	command := exec.Command("ps", "-o", "lstart=", "-p", strconv.Itoa(pid))
	command.Env = append(os.Environ(), "LC_ALL=C", "TZ=UTC")
	out, err := command.Output()
	if err != nil {
		t.Fatal(err)
	}
	return strings.TrimSpace(string(out))
}

// nativeRecordStart is the procStart Claude Code itself records for pid:
// /proc start ticks on Linux, "ps -o lstart" text in UTC elsewhere.
func nativeRecordStart(t *testing.T, pid int) string {
	t.Helper()
	if runtime.GOOS == "linux" {
		ticks, err := procstart.Ticks(pid)
		if err != nil {
			t.Fatal(err)
		}
		return ticks
	}
	return claudeProcStart(t, pid)
}

type readyWriter struct {
	r   *Ready
	out chan<- Ready
}

func (w readyWriter) Write(p []byte) (int, error) {
	if err := json.Unmarshal(p, w.r); err == nil {
		w.out <- *w.r
	}
	return len(p), nil
}

func TestSendUsesControlSocketAndPreservesWrapper(t *testing.T) {
	home, regPath := shortTempDir(t, "cp-home-"), filepath.Join(t.TempDir(), "registry.db")
	socketDir := shortTempDir(t, "cp-socks-")
	s := surface.Session{ID: "sender", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Name: "helper", Status: surface.StatusIdle}
	reg, err := registry.Open(regPath)
	if err != nil {
		t.Fatal(err)
	}
	_ = reg.RecordObservedSession(s)
	_ = reg.Close()
	worker, _ := startWorker(t, Config{Home: home, RegistryPath: regPath, Session: s, SocketDir: socketDir})
	child := exec.Command(os.Args[0], "-test.run=TestClaudePeerFakeTarget", "--")
	child.Env = append(os.Environ(), "CLAUDEPEER_TARGET_DIR="+socketDir)
	stdout, err := child.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := child.Start(); err != nil {
		t.Fatal(err)
	}
	defer child.Process.Kill()
	reader := bufio.NewReader(stdout)
	var target Ready
	readyLine, err := reader.ReadString('\n')
	if err != nil {
		t.Fatal(err)
	}
	if err := json.Unmarshal([]byte(readyLine), &target); err != nil {
		t.Fatal(err)
	}
	result, err := Send(context.Background(), worker.ControlPath, s.ID, target.SocketPath, "status ping")
	if err != nil || result == nil || !result.Accepted {
		t.Fatalf("result=%+v err=%v", result, err)
	}
	line, _ := reader.ReadString('\n')
	var sent frame
	if err := json.Unmarshal([]byte(line), &sent); err != nil {
		t.Fatalf("invalid frame=%s: %v", line, err)
	}
	var sentBody messageBody
	if err := json.Unmarshal(sent.Message, &sentBody); err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(sentBody.Content, "cross-session-message") || !strings.Contains(sentBody.Content, "from-session=\""+surface.PeerUUID(s.Surface, s.ID)+"\"") || strings.Contains(sentBody.Content, "from-mode") {
		t.Fatalf("frame=%s", line)
	}
	reg, err = registry.Open(regPath)
	if err != nil {
		t.Fatal(err)
	}
	defer reg.Close()
	history, err := reg.ListHistory(10, s.ID)
	if err != nil {
		t.Fatal(err)
	}
	for _, entry := range history {
		if entry.SessionID == s.ID && entry.SourceSessionID == s.ID {
			t.Fatalf("history=%+v, want no row from the sender to itself", history)
		}
	}
}

func TestClaudePeerFakeTarget(t *testing.T) {
	if os.Getenv("CLAUDEPEER_TARGET_DIR") == "" {
		return
	}
	path := filepath.Join(os.Getenv("CLAUDEPEER_TARGET_DIR"), strconv.Itoa(os.Getpid())+".sock")
	ln, err := net.Listen("unix", path)
	if err != nil {
		os.Exit(2)
	}
	defer ln.Close()
	defer os.Remove(path)
	_ = json.NewEncoder(os.Stdout).Encode(Ready{PID: os.Getpid(), SocketPath: path})
	c, err := ln.Accept()
	if err != nil {
		os.Exit(3)
	}
	line, _ := bufio.NewReader(c).ReadString('\n')
	_ = c.(*net.UnixConn).CloseWrite()
	_ = c.Close()
	_, _ = os.Stdout.WriteString(line)
	os.Exit(0)
}

func shortTempDir(t *testing.T, prefix string) string {
	t.Helper()
	path, err := os.MkdirTemp("/tmp", prefix)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { os.RemoveAll(path) })
	return path
}

func TestPeerQueueDedupIsScopedToRecipientAndRejectsReadOnly(t *testing.T) {
	regPath := filepath.Join(t.TempDir(), "registry.db")
	reg, err := registry.Open(regPath)
	if err != nil {
		t.Fatal(err)
	}
	defer reg.Close()
	msg := frame{MsgV: 1, MsgID: uuid.NewString(), Type: "user", From: "uds:" + filepath.Join(t.TempDir(), "999999.sock"), Message: mustJSON(messageBody{Role: "user", Content: "untrusted peer input"})}
	for _, id := range []string{"a", "b", "readonly"} {
		s := surface.Session{ID: id, Surface: surface.KindNotion, RuntimeKind: surface.RuntimeNotionWeb, Status: surface.StatusIdle}
		if id == "readonly" {
			s.Surface = surface.KindCodex
			s.RuntimeKind = surface.RuntimeCodexDesktop
			s.Transport = "readOnly"
		}
		if err := reg.RecordObservedSession(s); err != nil {
			t.Fatal(err)
		}
		worker, _ := startWorker(t, Config{Home: shortTempDir(t, "cp-home-"), RegistryPath: regPath, Session: s, SocketDir: shortTempDir(t, "cp-socks-")})
		sendFrames(t, worker.SocketPath, msg)
		sendFrames(t, worker.SocketPath, msg)
	}
	if reg.QueueCount("a") != 1 || reg.QueueCount("b") != 1 || reg.QueueCount("readonly") != 0 {
		t.Fatalf("recipient dedup or read-only gate failed: a=%d b=%d readonly=%d", reg.QueueCount("a"), reg.QueueCount("b"), reg.QueueCount("readonly"))
	}
	history, err := reg.ListHistory(10, "readonly")
	if err != nil {
		t.Fatal(err)
	}
	rejected := 0
	for _, entry := range history {
		if entry.Kind == "peer_rejected" {
			rejected++
		}
	}
	if rejected != 2 {
		t.Fatalf("read-only target did not reject both frames: %+v", history)
	}
}

func TestPeerClientCancellationBoundsUnresponsiveControl(t *testing.T) {
	home := shortTempDir(t, "cp-cancel-")
	path := WorkerControlPath(home, "test", 1)
	if err := os.MkdirAll(filepath.Dir(path), 0700); err != nil {
		t.Fatal(err)
	}
	ln, err := net.Listen("unix", path)
	if err != nil {
		t.Fatal(err)
	}
	defer ln.Close()
	done := make(chan struct{})
	go func() {
		defer close(done)
		conn, err := ln.Accept()
		if err != nil {
			return
		}
		defer conn.Close()
		_, _ = io.Copy(io.Discard, conn)
	}()
	ctx, cancel := context.WithTimeout(context.Background(), 50*time.Millisecond)
	defer cancel()
	started := time.Now()
	_, err = Send(ctx, path, "sender", "/tmp/cc-socks/1.sock", "hello")
	if !surface.IsDeliveryOutcomeUnknown(err) || time.Since(started) > time.Second {
		t.Fatalf("cancel err=%v elapsed=%s", err, time.Since(started))
	}
	<-done
}

func TestHeartbeatRestoresRemovedRecordWithoutReplacingForeignRecord(t *testing.T) {
	previous := heartbeatInterval
	heartbeatInterval = 200 * time.Millisecond
	t.Cleanup(func() { heartbeatInterval = previous })
	home, regPath := shortTempDir(t, "cp-heartbeat-"), filepath.Join(t.TempDir(), "registry.db")
	s := surface.Session{ID: "owned", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Name: "owned", Status: surface.StatusIdle}
	reg, err := registry.Open(regPath)
	if err != nil {
		t.Fatal(err)
	}
	defer reg.Close()
	if err := reg.RecordObservedSession(s); err != nil {
		t.Fatal(err)
	}
	worker, stop := startWorker(t, Config{Home: home, RegistryPath: regPath, Session: s, SocketDir: shortTempDir(t, "cp-socks-")})
	path := filepath.Join(home, ".claude", "sessions", strconv.Itoa(worker.PID)+".json")
	if err := os.Remove(path); err != nil {
		t.Fatal(err)
	}
	deadline := time.Now().Add(5 * time.Second)
	for {
		var record sessionRecord
		data, err := os.ReadFile(path)
		if err == nil && json.Unmarshal(data, &record) == nil && record.Agenthail == "peer-worker" && record.PID == worker.PID && record.MessagingSocketPath == worker.SocketPath {
			break
		}
		if time.Now().After(deadline) {
			t.Fatal("missing record was not restored")
		}
		time.Sleep(time.Millisecond)
	}
	// The restore just completed a heartbeat cycle; writing now keeps the foreign
	// record clear of the next cycle's ownership check and rename.
	foreign := []byte(`{"agenthail":"someone-else"}`)
	if err := os.WriteFile(path, foreign, 0600); err != nil {
		t.Fatal(err)
	}
	time.Sleep(3 * heartbeatInterval)
	if data, err := os.ReadFile(path); err != nil || string(data) != string(foreign) {
		t.Fatalf("foreign record overwritten: %s %v", data, err)
	}
	stop()
	if data, err := os.ReadFile(path); err != nil || string(data) != string(foreign) {
		t.Fatalf("worker exit removed a foreign record: %s %v", data, err)
	}
}

func TestReconcileRemovesDeadManifestOwnedArtifacts(t *testing.T) {
	home := shortTempDir(t, "cp-reconcile-")
	socketDir := filepath.Join(home, "socks")
	if err := os.MkdirAll(socketDir, 0700); err != nil {
		t.Fatal(err)
	}
	pid := 999999
	generation := "old"
	controlPath := WorkerControlPath(home, generation, pid)
	manifestPath := WorkerManifestPath(home, generation, pid)
	if err := os.MkdirAll(filepath.Dir(controlPath), 0700); err != nil {
		t.Fatal(err)
	}
	for _, path := range []string{controlPath, filepath.Join(socketDir, strconv.Itoa(pid)+".sock")} {
		listener, err := net.ListenUnix("unix", &net.UnixAddr{Name: path, Net: "unix"})
		if err != nil {
			t.Fatal(err)
		}
		listener.SetUnlinkOnClose(false)
		listener.Close()
	}
	controlDevice, controlInode, err := socketIdentity(controlPath)
	if err != nil {
		t.Fatal(err)
	}
	socketPath := filepath.Join(socketDir, strconv.Itoa(pid)+".sock")
	socketDevice, socketInode, err := socketIdentity(socketPath)
	if err != nil {
		t.Fatal(err)
	}
	recordPath := filepath.Join(home, ".claude", "sessions", strconv.Itoa(pid)+".json")
	record := sessionRecord{PID: pid, SessionID: "owned", ProcStart: "dead", Agenthail: "peer-worker"}
	if err := writeExclusiveJSON(recordPath, record); err != nil {
		t.Fatal(err)
	}
	manifest := OwnershipManifest{Agenthail: "peer-worker", State: "ready", Generation: generation, SourceID: "source", PID: pid, ProcStart: "dead", ControlPath: controlPath, ControlDevice: controlDevice, ControlInode: controlInode, SocketPath: socketPath, SocketDevice: socketDevice, SocketInode: socketInode, RecordPath: recordPath}
	if err := writeExclusiveJSON(manifestPath, manifest); err != nil {
		t.Fatal(err)
	}
	if err := Reconcile(home, socketDir); err != nil {
		t.Fatal(err)
	}
	for _, path := range []string{controlPath, manifest.SocketPath, recordPath, manifestPath} {
		if _, err := os.Lstat(path); !os.IsNotExist(err) {
			t.Fatalf("stale artifact remains %s: %v", path, err)
		}
	}
}

func TestReconcileRemovesDeadRelayManifestWithoutTouchingForeignSocket(t *testing.T) {
	home := shortTempDir(t, "cp-relay-reconcile-")
	socketDir := filepath.Join(home, "socks")
	if err := os.MkdirAll(socketDir, 0700); err != nil {
		t.Fatal(err)
	}
	pid := 999999
	generation := "relay-old"
	manifestPath := WorkerManifestPath(home, generation, pid)
	socketPath := filepath.Join(socketDir, strconv.Itoa(pid)+".sock")
	listener, err := net.ListenUnix("unix", &net.UnixAddr{Name: socketPath, Net: "unix"})
	if err != nil {
		t.Fatal(err)
	}
	listener.SetUnlinkOnClose(false)
	listener.Close()
	socketDevice, socketInode, err := socketIdentity(socketPath)
	if err != nil {
		t.Fatal(err)
	}
	manifest := OwnershipManifest{Agenthail: "peer-relay", State: "ready", Generation: generation, SourceID: "source", PID: pid, ProcStart: "dead", SocketPath: socketPath, SocketDevice: socketDevice, SocketInode: socketInode}
	if err := writeExclusiveJSON(manifestPath, manifest); err != nil {
		t.Fatal(err)
	}
	foreignPath := filepath.Join(socketDir, "999998.sock")
	foreign, err := net.ListenUnix("unix", &net.UnixAddr{Name: foreignPath, Net: "unix"})
	if err != nil {
		t.Fatal(err)
	}
	defer foreign.Close()
	foreign.SetUnlinkOnClose(false)
	if err := Reconcile(home, socketDir); err != nil {
		t.Fatal(err)
	}
	for _, path := range []string{socketPath, manifestPath} {
		if _, err := os.Lstat(path); !os.IsNotExist(err) {
			t.Fatalf("dead relay artifact remains %s: %v", path, err)
		}
	}
	if _, err := os.Lstat(foreignPath); err != nil {
		t.Fatalf("foreign socket was touched: %v", err)
	}
}

func TestReconcilePreservesPendingSocketWithoutIdentity(t *testing.T) {
	home := shortTempDir(t, "cp-pending-ambiguous-")
	socketDir := filepath.Join(home, "socks")
	if err := os.MkdirAll(socketDir, 0700); err != nil {
		t.Fatal(err)
	}
	pid := 999999
	generation := "pending"
	controlPath := WorkerControlPath(home, generation, pid)
	manifestPath := WorkerManifestPath(home, generation, pid)
	socketPath := filepath.Join(socketDir, strconv.Itoa(pid)+".sock")
	pending := OwnershipManifest{Agenthail: "peer-worker", State: "starting", Generation: generation, SourceID: "source", PID: pid, ProcStart: "dead", ControlPath: controlPath, SocketPath: socketPath, RecordPath: filepath.Join(home, ".claude", "sessions", strconv.Itoa(pid)+".json")}
	if err := writeExclusiveJSON(manifestPath, pending); err != nil {
		t.Fatal(err)
	}
	listener, err := net.ListenUnix("unix", &net.UnixAddr{Name: socketPath, Net: "unix"})
	if err != nil {
		t.Fatal(err)
	}
	listener.SetUnlinkOnClose(false)
	listener.Close()
	if err := Reconcile(home, socketDir); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Lstat(socketPath); err != nil {
		t.Fatalf("ambiguous pending socket was removed: %v", err)
	}
	if _, err := os.Lstat(manifestPath); !os.IsNotExist(err) {
		t.Fatalf("stale manifest remains: %v", err)
	}
}

func TestReconcilePreservesLiveAndAmbiguousArtifacts(t *testing.T) {
	home := shortTempDir(t, "cp-preserve-")
	socketDir := filepath.Join(home, "socks")
	if err := os.MkdirAll(socketDir, 0700); err != nil {
		t.Fatal(err)
	}
	legacyDir := filepath.Join(home, ".agenthail", "peers")
	if err := os.MkdirAll(legacyDir, 0700); err != nil {
		t.Fatal(err)
	}
	livePath := filepath.Join(legacyDir, "live.sock")
	live, err := net.Listen("unix", livePath)
	if err != nil {
		t.Fatal(err)
	}
	defer live.Close()
	foreignPath := filepath.Join(legacyDir, "foreign.sock")
	if err := os.WriteFile(foreignPath, []byte("not a socket"), 0600); err != nil {
		t.Fatal(err)
	}
	pid := os.Getpid()
	started := claudeProcStart(t, pid)
	generation := "ambiguous"
	controlPath := WorkerControlPath(home, generation, pid)
	manifestPath := WorkerManifestPath(home, generation, pid)
	if err := os.MkdirAll(filepath.Dir(controlPath), 0700); err != nil {
		t.Fatal(err)
	}
	control, err := net.Listen("unix", controlPath)
	if err != nil {
		t.Fatal(err)
	}
	defer control.Close()
	peerPath := filepath.Join(socketDir, strconv.Itoa(pid)+".sock")
	peer, err := net.Listen("unix", peerPath)
	if err != nil {
		t.Fatal(err)
	}
	defer peer.Close()
	controlDevice, controlInode, err := socketIdentity(controlPath)
	if err != nil {
		t.Fatal(err)
	}
	socketDevice, socketInode, err := socketIdentity(peerPath)
	if err != nil {
		t.Fatal(err)
	}
	recordPath := filepath.Join(home, ".claude", "sessions", strconv.Itoa(pid)+".json")
	record := sessionRecord{PID: pid, SessionID: "ambiguous", ProcStart: started, Agenthail: "peer-worker"}
	if err := writeExclusiveJSON(recordPath, record); err != nil {
		t.Fatal(err)
	}
	manifest := OwnershipManifest{Agenthail: "peer-worker", State: "ready", Generation: generation, SourceID: "source", PID: pid, ProcStart: started, ControlPath: controlPath, ControlDevice: controlDevice, ControlInode: controlInode, SocketPath: peerPath, SocketDevice: socketDevice, SocketInode: socketInode, RecordPath: recordPath}
	if err := writeExclusiveJSON(manifestPath, manifest); err != nil {
		t.Fatal(err)
	}
	if err := Reconcile(home, socketDir); err != nil {
		t.Fatal(err)
	}
	for _, path := range []string{livePath, foreignPath, controlPath, recordPath, manifestPath} {
		if _, err := os.Lstat(path); err != nil {
			t.Fatalf("reconcile removed ambiguous artifact %s: %v", path, err)
		}
	}
}

func TestReconcileIgnoresLegacySocketNamespace(t *testing.T) {
	home := shortTempDir(t, "cp-legacy-")
	legacyDir := filepath.Join(home, ".agenthail", "peers")
	if err := os.MkdirAll(legacyDir, 0700); err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(legacyDir, "0123456789abcdef01234567.sock")
	listener, err := net.ListenUnix("unix", &net.UnixAddr{Name: path, Net: "unix"})
	if err != nil {
		t.Fatal(err)
	}
	listener.SetUnlinkOnClose(false)
	listener.Close()
	if err := Reconcile(home, filepath.Join(home, "socks")); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Lstat(path); err != nil {
		t.Fatalf("unowned legacy socket was removed: %v", err)
	}
}

func TestReconcilePreservesReplacementSocketAtReusedPIDPath(t *testing.T) {
	home := shortTempDir(t, "cp-replaced-")
	socketDir := filepath.Join(home, "socks")
	if err := os.MkdirAll(socketDir, 0700); err != nil {
		t.Fatal(err)
	}
	pid := 999999
	generation := "stale"
	controlPath := WorkerControlPath(home, generation, pid)
	manifestPath := WorkerManifestPath(home, generation, pid)
	if err := os.MkdirAll(filepath.Dir(controlPath), 0700); err != nil {
		t.Fatal(err)
	}
	peerPath := filepath.Join(socketDir, strconv.Itoa(pid)+".sock")
	for _, path := range []string{controlPath, peerPath} {
		listener, err := net.ListenUnix("unix", &net.UnixAddr{Name: path, Net: "unix"})
		if err != nil {
			t.Fatal(err)
		}
		listener.SetUnlinkOnClose(false)
		listener.Close()
	}
	controlDevice, controlInode, err := socketIdentity(controlPath)
	if err != nil {
		t.Fatal(err)
	}
	socketDevice, socketInode, err := socketIdentity(peerPath)
	if err != nil {
		t.Fatal(err)
	}
	recordPath := filepath.Join(home, ".claude", "sessions", strconv.Itoa(pid)+".json")
	record := sessionRecord{PID: pid, SessionID: "stale", ProcStart: "dead", Agenthail: "peer-worker"}
	if err := writeExclusiveJSON(recordPath, record); err != nil {
		t.Fatal(err)
	}
	manifest := OwnershipManifest{Agenthail: "peer-worker", State: "ready", Generation: generation, SourceID: "source", PID: pid, ProcStart: "dead", ControlPath: controlPath, ControlDevice: controlDevice, ControlInode: controlInode, SocketPath: peerPath, SocketDevice: socketDevice, SocketInode: socketInode, RecordPath: recordPath}
	if err := writeExclusiveJSON(manifestPath, manifest); err != nil {
		t.Fatal(err)
	}
	// Bound beside the stale socket while it still exists, the replacement
	// cannot take its inode.
	replacementPath := filepath.Join(socketDir, "replacement.sock")
	replacement, err := net.ListenUnix("unix", &net.UnixAddr{Name: replacementPath, Net: "unix"})
	if err != nil {
		t.Fatal(err)
	}
	replacement.SetUnlinkOnClose(false)
	defer replacement.Close()
	if err := os.Rename(replacementPath, peerPath); err != nil {
		t.Fatal(err)
	}
	if err := Reconcile(home, socketDir); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Lstat(peerPath); err != nil {
		t.Fatalf("replacement socket was removed: %v", err)
	}
	for _, path := range []string{controlPath, recordPath, manifestPath} {
		if _, err := os.Lstat(path); !os.IsNotExist(err) {
			t.Fatalf("stale owned artifact remains %s: %v", path, err)
		}
	}
}

func TestReconcilePreservesListeningSocketThatReusedTheStaleInode(t *testing.T) {
	home := shortTempDir(t, "cp-reused-")
	socketDir := filepath.Join(home, "socks")
	if err := os.MkdirAll(socketDir, 0700); err != nil {
		t.Fatal(err)
	}
	pid := 999998
	generation := "stale"
	manifestPath := WorkerManifestPath(home, generation, pid)
	if err := os.MkdirAll(filepath.Dir(manifestPath), 0700); err != nil {
		t.Fatal(err)
	}
	peerPath := filepath.Join(socketDir, strconv.Itoa(pid)+".sock")
	replacement, err := net.Listen("unix", peerPath)
	if err != nil {
		t.Fatal(err)
	}
	defer replacement.Close()
	device, inode, err := socketIdentity(peerPath)
	if err != nil {
		t.Fatal(err)
	}
	manifest := OwnershipManifest{Agenthail: "peer-relay", State: "ready", Generation: generation, SourceID: "source", PID: pid, ProcStart: "dead", SocketPath: peerPath, SocketDevice: device, SocketInode: inode}
	if err := writeExclusiveJSON(manifestPath, manifest); err != nil {
		t.Fatal(err)
	}
	if err := Reconcile(home, socketDir); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Lstat(peerPath); err != nil {
		t.Fatalf("listening socket with the stale identity was removed: %v", err)
	}
}

func TestReconcileKeepsStaleSocketWhenLivenessIsAmbiguous(t *testing.T) {
	home := shortTempDir(t, "cp-ambiguous-")
	socketDir := filepath.Join(home, "socks")
	if err := os.MkdirAll(socketDir, 0700); err != nil {
		t.Fatal(err)
	}
	pid := 999997
	generation := "stale"
	manifestPath := WorkerManifestPath(home, generation, pid)
	if err := os.MkdirAll(filepath.Dir(manifestPath), 0700); err != nil {
		t.Fatal(err)
	}
	peerPath := filepath.Join(socketDir, strconv.Itoa(pid)+".sock")
	listener, err := net.ListenUnix("unix", &net.UnixAddr{Name: peerPath, Net: "unix"})
	if err != nil {
		t.Fatal(err)
	}
	listener.SetUnlinkOnClose(false)
	listener.Close()
	device, inode, err := socketIdentity(peerPath)
	if err != nil {
		t.Fatal(err)
	}
	manifest := OwnershipManifest{Agenthail: "peer-relay", State: "ready", Generation: generation, SourceID: "source", PID: pid, ProcStart: "dead", SocketPath: peerPath, SocketDevice: device, SocketInode: inode}
	if err := writeExclusiveJSON(manifestPath, manifest); err != nil {
		t.Fatal(err)
	}
	original := dialSocket
	dialSocket = func(string) (net.Conn, error) { return nil, os.ErrDeadlineExceeded }
	defer func() { dialSocket = original }()
	if err := Reconcile(home, socketDir); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Lstat(peerPath); err != nil {
		t.Fatalf("socket removed on an ambiguous liveness probe: %v", err)
	}
	if _, err := os.Lstat(manifestPath); err != nil {
		t.Fatalf("the manifest of a kept socket was removed, so no later reconciliation can remove the socket: %v", err)
	}
	dialSocket = original
	if err := Reconcile(home, socketDir); err != nil {
		t.Fatal(err)
	}
	for _, path := range []string{peerPath, manifestPath} {
		if _, err := os.Lstat(path); !os.IsNotExist(err) {
			t.Fatalf("%s survived the reconciliation that found its socket stale: %v", filepath.Base(path), err)
		}
	}
}

func TestReconcileRequiresLaunchTokenBeforeSignallingAProcess(t *testing.T) {
	home := shortTempDir(t, "cp-token-")
	socketDir := filepath.Join(home, "socks")
	token := uuid.NewString()
	command := exec.Command("/bin/sh", "-c", testkit.WhileTestRuns("1"), "agenthail", "claude-peer-worker", token)
	if err := command.Start(); err != nil {
		t.Fatal(err)
	}
	exited := make(chan struct{})
	go func() { _ = command.Wait(); close(exited) }()
	t.Cleanup(func() { _ = command.Process.Kill(); <-exited })
	pid := command.Process.Pid
	generation := "token"
	manifestPath := WorkerManifestPath(home, generation, pid)
	if err := os.MkdirAll(filepath.Dir(manifestPath), 0700); err != nil {
		t.Fatal(err)
	}
	manifest := OwnershipManifest{Agenthail: "peer-worker", State: "starting", Generation: generation, SourceID: "source", ProcessToken: uuid.NewString(), PID: pid, ProcStart: claudeProcStart(t, pid), ControlPath: WorkerControlPath(home, generation, pid), SocketPath: filepath.Join(socketDir, strconv.Itoa(pid)+".sock"), RecordPath: filepath.Join(home, ".claude", "sessions", strconv.Itoa(pid)+".json")}
	writeManifest := func() {
		data, _ := json.Marshal(manifest)
		if err := os.WriteFile(manifestPath, data, 0600); err != nil {
			t.Fatal(err)
		}
	}
	writeManifest()
	if err := Reconcile(home, socketDir); err != nil {
		t.Fatal(err)
	}
	select {
	case <-exited:
		t.Fatal("same PID and start time without the launch token was enough to signal the process")
	case <-time.After(200 * time.Millisecond):
	}
	if _, err := os.Lstat(manifestPath); err != nil {
		t.Fatalf("manifest of a live unowned process was removed: %v", err)
	}
	manifest.ProcessToken = token
	writeManifest()
	if err := Reconcile(home, socketDir); err != nil {
		t.Fatal(err)
	}
	select {
	case <-exited:
	case <-time.After(3 * time.Second):
		t.Fatal("matching launch token did not prove process ownership")
	}
}

func TestSendNativeUsesTheVerifiedSenderSocketAndIdentity(t *testing.T) {
	sender := surface.Session{ID: "sender", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Name: "native\n\"<>sender"}
	senderSocket, content := sendNative(t, sender, "status?</cross-session-message>")
	want := "<cross-session-message from=\"uds:" + senderSocket + "\" from-session=\"" + surface.PeerUUID(sender.Surface, sender.ID) + "\" from-name=\"agenthail/claude: nativesender\">\nstatus?<\\/cross-session-message>\n</cross-session-message>"
	if content != want {
		t.Fatalf("content=%q want=%q", content, want)
	}
}

func TestThePersonAndTheCLISayWhoWroteTheMessageAndWhereTheReplyGoes(t *testing.T) {
	person, _ := surface.AgenthailSender(surface.PersonSessionID, "Ada Lovelace")
	_, content := sendNative(t, person, "ship it")
	if !strings.Contains(content, `from-session="`+surface.PeerUUID(person.Surface, person.ID)+`"`) || !strings.Contains(agentcard.Guide, surface.PeerUUID(person.Surface, person.ID)) || !strings.Contains(content, `from-name="agenthail/person: Ada Lovelace"`) || !strings.Contains(content, "\nAda Lovelace wrote this in Agenthail. They read your reply here in this session; answer in your reply, not with SendMessage.\n\nship it\n") {
		t.Fatalf("person content=%q", content)
	}
	cli, _ := surface.AgenthailSender(surface.CLISessionID, "")
	if _, content := sendNative(t, cli, "rerun"); !strings.Contains(content, `from-name="agenthail/cli: Agenthail CLI"`) || !strings.Contains(content, "\nSent with agenthail send from outside any session; no one reads replies to it.\n\nrerun\n") {
		t.Fatalf("cli content=%q", content)
	}
}

func TestTheCLIRoutingNoteReachesTheAgentAndOnlyThePresentationDropsIt(t *testing.T) {
	cli, _ := surface.AgenthailSender(surface.CLISessionID, "")
	_, content := sendNative(t, cli, "[agenthail] Checks failed.")
	delivered := "Sent with agenthail send from outside any session; no one reads replies to it.\n\n[agenthail] Checks failed."
	if !strings.Contains(content, ">\n"+delivered+"\n</cross-session-message>") {
		t.Fatalf("the agent got %q; want the routing note and tag byte for byte", content)
	}
	shown := surface.PresentTimelineItem(surface.TimelineItem{Kind: "message", Role: "peer", Origin: "peer", Sender: surface.CLIPeerSender, Title: surface.CLIPeerSender, Text: delivered})
	if shown.Text != "Checks failed." || shown.Agent == nil || shown.Agent.Summary != "Checks failed." {
		t.Fatalf("the apps show %q (%+v)", shown.Text, shown.Agent)
	}
}

func sendNative(t *testing.T, sender surface.Session, message string) (string, string) {
	t.Helper()
	if err := os.MkdirAll(SocketDir(), 0700); err != nil {
		t.Fatal(err)
	}
	name := uuid.NewString()
	senderSocket := filepath.Join(SocketDir(), "native-sender-"+name+".sock")
	targetSocket := filepath.Join(SocketDir(), strconv.Itoa(os.Getpid())+".sock")
	if _, err := os.Lstat(targetSocket); !os.IsNotExist(err) {
		t.Fatalf("test target socket already exists: %v", err)
	}
	senderListener, err := net.Listen("unix", senderSocket)
	if err != nil {
		t.Fatal(err)
	}
	defer senderListener.Close()
	targetListener, err := net.Listen("unix", targetSocket)
	if err != nil {
		t.Fatal(err)
	}
	defer targetListener.Close()
	received := make(chan frame, 1)
	serveErr := make(chan error, 1)
	go func() {
		conn, err := targetListener.Accept()
		if err != nil {
			serveErr <- err
			return
		}
		defer conn.Close()
		var got frame
		err = json.NewDecoder(conn).Decode(&got)
		if err == nil {
			received <- got
		}
		serveErr <- err
	}()
	result, err := SendNative(context.Background(), t.TempDir(), sender, senderSocket, targetSocket, "", message)
	if err != nil || result == nil || !result.Accepted {
		t.Fatalf("result=%+v err=%v", result, err)
	}
	var got frame
	select {
	case got = <-received:
	case <-time.After(time.Second):
		t.Fatal("native frame was not received")
	}
	if err := <-serveErr; err != nil {
		t.Fatal(err)
	}
	if got.From != "uds:"+senderSocket {
		t.Fatalf("from=%q", got.From)
	}
	var body messageBody
	if err := json.Unmarshal(got.Message, &body); err != nil {
		t.Fatal(err)
	}
	return senderSocket, body.Content
}

func TestHeartbeatRewritesRecordOnlyWhenItChanges(t *testing.T) {
	previous := heartbeatInterval
	heartbeatInterval = 100 * time.Millisecond
	t.Cleanup(func() { heartbeatInterval = previous })
	home, regPath := shortTempDir(t, "cp-quiet-"), filepath.Join(t.TempDir(), "registry.db")
	s := surface.Session{ID: "quiet", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Name: "quiet", Status: surface.StatusIdle}
	reg, err := registry.Open(regPath)
	if err != nil {
		t.Fatal(err)
	}
	defer reg.Close()
	if err := reg.RecordObservedSession(s); err != nil {
		t.Fatal(err)
	}
	worker, stop := startWorker(t, Config{Home: home, RegistryPath: regPath, Session: s, SocketDir: shortTempDir(t, "cp-socks-")})
	defer stop()
	path := filepath.Join(home, ".claude", "sessions", strconv.Itoa(worker.PID)+".json")
	readRecord := func() (sessionRecord, []byte) {
		data, err := os.ReadFile(path)
		if err != nil {
			t.Fatal(err)
		}
		var record sessionRecord
		if err := json.Unmarshal(data, &record); err != nil {
			t.Fatal(err)
		}
		return record, data
	}
	time.Sleep(3 * heartbeatInterval)
	_, settled := readRecord()
	time.Sleep(5 * heartbeatInterval)
	if _, current := readRecord(); string(current) != string(settled) {
		t.Fatalf("unchanged record was rewritten:\nbefore %s\nafter  %s", settled, current)
	}
	s.Status = surface.StatusBusy
	if err := reg.RecordObservedSession(s); err != nil {
		t.Fatal(err)
	}
	deadline := time.Now().Add(5 * time.Second)
	for {
		if record, _ := readRecord(); record.Status == "busy" && record.StatusUpdatedAt > 0 {
			break
		}
		if time.Now().After(deadline) {
			t.Fatal("status change was not published")
		}
		time.Sleep(10 * time.Millisecond)
	}
}

func TestValidateTargetSocketAcceptsAnyPrivateClaudeSocketDirectory(t *testing.T) {
	t.Setenv(SocketDirEnv, "")
	claudeTmp := shortTempDir(t, "cp-tmp-")
	t.Setenv("XDG_RUNTIME_DIR", t.TempDir())
	t.Setenv("TMPDIR", t.TempDir())
	namespace := filepath.Join(claudeTmp, "cc-socks")
	long := filepath.Join(claudeTmp, "cc-socks-"+strconv.Itoa(os.Getuid()))
	other := filepath.Join(claudeTmp, "elsewhere")
	shared := filepath.Join(claudeTmp, "shared", "cc-socks")
	for _, dir := range []string{namespace, long, other, shared} {
		if err := os.MkdirAll(dir, 0700); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.Chmod(shared, 0777); err != nil {
		t.Fatal(err)
	}
	pid := strconv.Itoa(os.Getpid())
	targets := map[string]bool{
		filepath.Join(namespace, pid+".sock"):          true,
		filepath.Join(namespace, pid+"-0a1b2c3d.sock"): true,
		filepath.Join(long, pid+".sock"):               true,
		filepath.Join(other, pid+".sock"):              false,
		filepath.Join(shared, pid+".sock"):             false,
		filepath.Join(namespace, pid+"-xyz.sock"):      false,
	}
	for target := range targets {
		listener, err := net.Listen("unix", target)
		if err != nil {
			t.Fatal(err)
		}
		defer listener.Close()
	}
	configured := filepath.Join(claudeTmp, "configured")
	for target, want := range targets {
		if err := validateTargetSocket(configured, target); (err == nil) != want {
			t.Errorf("%s: accepted=%v, want %v (%v)", target, err == nil, want, err)
		}
	}
}

func TestPeerMessageForAHostsSessionIsHeldForThatHostWithItsSender(t *testing.T) {
	regPath := filepath.Join(t.TempDir(), "registry.db")
	reg, err := registry.Open(regPath)
	if err != nil {
		t.Fatal(err)
	}
	defer reg.Close()
	identity, err := reg.HostIdentity()
	if err != nil {
		t.Fatal(err)
	}
	if _, err := reg.AddHost(registry.PairedHost{ID: "h0123456789ab", Name: "vps", Endpoint: "https://vps.example.ts.net:7412", Address: "100.64.0.2", Token: "ahd_synthetic"}); err != nil {
		t.Fatal(err)
	}
	remote := surface.Session{ID: "remote-a", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Name: "builder", Status: surface.StatusIdle}
	if _, _, err := reg.ApplyHostCatalogRow("h0123456789ab", registry.HostCatalogRow{Session: remote, EntityID: "h0123456789ab::remote-a", Projection: []byte(`{"id":"h0123456789ab::remote-a","alias":"builder"}`), ObservedAt: time.Now().UTC()}); err != nil {
		t.Fatal(err)
	}
	native := surface.Session{ID: uuid.NewString(), Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Name: "reviewer", Status: surface.StatusIdle}
	if err := reg.RecordObservedSession(native); err != nil {
		t.Fatal(err)
	}
	home, socketDir := shortTempDir(t, "cp-home-"), shortTempDir(t, "cp-socks-")
	stand := exec.Command("sleep", "30")
	if err := stand.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = stand.Process.Kill(); _ = stand.Wait() })
	nativeSocket := filepath.Join(socketDir, strconv.Itoa(stand.Process.Pid)+".sock")
	listener, err := net.Listen("unix", nativeSocket)
	if err != nil {
		t.Fatal(err)
	}
	defer listener.Close()
	// The reviewer's Claude reads each receipt and hangs up, as Claude does.
	go func() {
		for {
			conn, err := listener.Accept()
			if err != nil {
				return
			}
			_, _ = io.Copy(io.Discard, conn)
			_ = conn.Close()
		}
	}()
	procStart := nativeRecordStart(t, stand.Process.Pid)
	if err := os.MkdirAll(filepath.Join(surface.ClaudeConfigDir(home), "sessions"), 0700); err != nil {
		t.Fatal(err)
	}
	record, _ := json.Marshal(sessionRecord{PID: stand.Process.Pid, SessionID: native.ID, ProcStart: procStart, MessagingSocketPath: nativeSocket})
	if err := os.WriteFile(filepath.Join(surface.ClaudeConfigDir(home), "sessions", strconv.Itoa(stand.Process.Pid)+".json"), record, 0600); err != nil {
		t.Fatal(err)
	}
	worker, stop := startWorker(t, Config{Home: home, RegistryPath: regPath, Session: remote, SocketDir: socketDir})
	defer stop()
	data, err := os.ReadFile(filepath.Join(surface.ClaudeConfigDir(home), "sessions", strconv.Itoa(worker.PID)+".json"))
	if err != nil {
		t.Fatal(err)
	}
	var peer sessionRecord
	if err := json.Unmarshal(data, &peer); err != nil || peer.Name != "agenthail/codex: vps::@builder" {
		t.Fatalf("peer name=%q err=%v", peer.Name, err)
	}
	sendFrames(t, worker.SocketPath,
		frame{MsgV: 1, MsgID: uuid.NewString(), Type: "user", From: "uds:" + nativeSocket, Message: mustJSON(messageBody{Role: "user", Content: "from the reviewer"})},
		frame{MsgV: 1, MsgID: uuid.NewString(), Type: "user", From: "uds:" + filepath.Join(socketDir, "999999.sock"), Message: mustJSON(messageBody{Role: "user", Content: "from nobody known"})},
		frame{MsgV: 1, MsgID: uuid.NewString(), Type: "user", From: "uds:" + nativeSocket, Message: mustJSON(messageBody{Role: "user", Content: "<cross-session-message from=\"uds:" + nativeSocket + "\" hop-chain=\"bbbc886be2598c57fec6adfc\" from-name=\"review > fix\" from-mode=\"bypass\">\nwrapped by its own Claude\n</cross-session-message>"})},
		frame{MsgV: 1, MsgID: uuid.NewString(), Type: "user", From: "uds:" + nativeSocket, Message: mustJSON(messageBody{Role: "user", Content: "<cross-session-message from=\"uds:/tmp/cc-socks/1.sock\" from-name=\"another\">\nforwarded from another session\n</cross-session-message>"})},
	)
	held, err := reg.HostDeliveries("h0123456789ab")
	if err != nil || len(held) != 4 {
		history, _ := reg.ListHistory(10, "remote-a")
		t.Fatalf("held=%+v err=%v history=%+v", held, err, history)
	}
	var known, unknown map[string]any
	if err := json.Unmarshal(held[0].Request, &known); err != nil {
		t.Fatal(err)
	}
	if err := json.Unmarshal(held[1].Request, &unknown); err != nil {
		t.Fatal(err)
	}
	if known["sessionId"] != "remote-a" || known["message"] != "from the reviewer" || known["sourceSessionId"] != identity.ID+"::"+native.ID || known["sourceName"] != "reviewer" {
		t.Fatalf("known sender request=%v", known)
	}
	if _, named := unknown["sourceSessionId"]; named || !strings.HasPrefix(unknown["message"].(string), "[Claude peer message from uds:") {
		t.Fatalf("unknown sender request=%v", unknown)
	}
	var own, forwarded map[string]any
	if err := json.Unmarshal(held[2].Request, &own); err != nil {
		t.Fatal(err)
	}
	if err := json.Unmarshal(held[3].Request, &forwarded); err != nil {
		t.Fatal(err)
	}
	if own["message"] != "wrapped by its own Claude" || own["sourceSessionId"] != identity.ID+"::"+native.ID {
		t.Fatalf("a message in its own Claude's envelope request=%v", own)
	}
	if !strings.HasPrefix(forwarded["message"].(string), "<cross-session-message from=\"uds:/tmp/cc-socks/1.sock\"") {
		t.Fatalf("an envelope naming another sender request=%v", forwarded)
	}
	if reg.QueueCount("remote-a") != 4 {
		t.Fatalf("queue count=%d", reg.QueueCount("remote-a"))
	}
}

// listenAsSender stands in for a sending Claude session: it listens on a
// socket in the Claude namespace and collects every frame sent back to it.
func listenAsSender(t *testing.T, socketDir string) (string, <-chan map[string]any) {
	t.Helper()
	return listenAs(t, socketDir, false)
}

// listenAs stands in for a native Claude socket. One that holds keeps every
// connection open after reading it, as a sender that never closes would.
func listenAs(t *testing.T, socketDir string, hold bool) (string, <-chan map[string]any) {
	t.Helper()
	stand := exec.Command("sleep", "30")
	if err := stand.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = stand.Process.Kill(); _ = stand.Wait() })
	socket := filepath.Join(socketDir, strconv.Itoa(stand.Process.Pid)+".sock")
	listener, err := net.Listen("unix", socket)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { listener.Close() })
	frames := make(chan map[string]any, 16)
	go func() {
		for {
			conn, err := listener.Accept()
			if err != nil {
				return
			}
			scanner := bufio.NewScanner(conn)
			for scanner.Scan() {
				var decoded map[string]any
				if json.Unmarshal(scanner.Bytes(), &decoded) == nil && decoded["type"] != "auth" {
					frames <- decoded
				}
			}
			if hold {
				t.Cleanup(func() { conn.Close() })
				continue
			}
			conn.Close()
		}
	}()
	return socket, frames
}

func nextFrame(t *testing.T, frames <-chan map[string]any) map[string]any {
	t.Helper()
	select {
	case f := <-frames:
		return f
	case <-time.After(5 * time.Second):
		t.Fatal("the sender received nothing")
		return nil
	}
}

func TestPeerMessageToASessionWithNoReplyRouteIsRefusedWithItsReason(t *testing.T) {
	regPath := filepath.Join(t.TempDir(), "registry.db")
	reg, err := registry.Open(regPath)
	if err != nil {
		t.Fatal(err)
	}
	defer reg.Close()
	unrepliable, err := reg.EnsureUnrepliableSender("h0123456789ab", "worker-1", "vps/builder")
	if err != nil {
		t.Fatal(err)
	}
	for _, test := range []struct {
		target string
		reason []string
	}{
		{target: surface.PersonSessionID, reason: []string{"not delivered", "the person, who reads this session", "Put your answer in your reply"}},
		{target: surface.CLISessionID, reason: []string{"not delivered", "Agenthail CLI", "no session reads it"}},
		{target: unrepliable, reason: []string{"not delivered", "vps/builder", "agenthail send h0123456789ab::worker-1"}},
	} {
		t.Run(test.target, func(t *testing.T) {
			session, err := reg.Session(test.target)
			if err != nil {
				t.Fatal(err)
			}
			socketDir := shortTempDir(t, "cp-socks-")
			senderSocket, received := listenAsSender(t, socketDir)
			worker, stop := startWorker(t, Config{Home: shortTempDir(t, "cp-home-"), RegistryPath: regPath, Session: *session, SocketDir: socketDir})
			defer stop()
			first, second := uuid.NewString(), uuid.NewString()
			sendFrames(t, worker.SocketPath,
				frame{MsgV: 1, MsgID: first, Type: "user", From: "uds:" + senderSocket, Message: mustJSON(messageBody{Role: "user", Content: "please rerun the build"})},
				frame{MsgV: 1, MsgID: second, Type: "user", From: "uds:" + senderSocket, Message: mustJSON(messageBody{Role: "user", Content: "did you see this?"})},
			)
			var receipts []map[string]any
			var notices []string
			deadline := time.After(5 * time.Second)
			for len(receipts) < 2 || len(notices) < 1 {
				select {
				case f := <-received:
					if f["type"] == "control" {
						receipts = append(receipts, f)
					} else {
						notices = append(notices, f["message"].(map[string]any)["content"].(string))
					}
				case <-deadline:
					t.Fatalf("receipts=%v notices=%v", receipts, notices)
				}
			}
			for i, id := range []string{first, second} {
				if receipts[i]["action"] != "peer_message_status" || receipts[i]["status"] != "refused" || receipts[i]["orig_msg_id"] != id {
					t.Fatalf("receipt %d=%v", i, receipts[i])
				}
			}
			for _, part := range append(test.reason, first) {
				if !strings.Contains(notices[0], part) {
					t.Fatalf("notice does not say %q: %s", part, notices[0])
				}
			}
			select {
			case f := <-received:
				t.Fatalf("the reason was sent more than once: %v", f)
			case <-time.After(200 * time.Millisecond):
			}
			history, err := reg.ListHistory(10, test.target)
			if err != nil {
				t.Fatal(err)
			}
			failed := 0
			for _, entry := range history {
				if entry.Kind == "peer_received" {
					t.Fatalf("refused frame recorded as received: %+v", entry)
				}
				if entry.Kind == "peer_rejected" && entry.SourceSessionID == "uds:"+senderSocket && strings.Contains(entry.Error, "not delivered") {
					failed++
				}
			}
			if failed != 2 {
				t.Fatalf("history=%+v", history)
			}
		})
	}
}

func TestReceiptsDoNotWaitForASenderThatNeverCloses(t *testing.T) {
	regPath := filepath.Join(t.TempDir(), "registry.db")
	reg, err := registry.Open(regPath)
	if err != nil {
		t.Fatal(err)
	}
	defer reg.Close()
	target := surface.Session{ID: uuid.NewString(), Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Name: "reviewer", Status: surface.StatusIdle}
	if err := reg.RecordObservedSession(target); err != nil {
		t.Fatal(err)
	}
	socketDir := shortTempDir(t, "cp-socks-")
	senderSocket, received := listenAs(t, socketDir, true)
	worker, stop := startWorker(t, Config{Home: shortTempDir(t, "cp-home-"), RegistryPath: regPath, Session: target, SocketDir: socketDir})
	defer stop()
	var frames []frame
	for range 3 {
		frames = append(frames, frame{MsgV: 1, MsgID: uuid.NewString(), Type: "user", From: "uds:" + senderSocket, Message: mustJSON(messageBody{Role: "user", Content: "please rerun the build"})})
	}
	sendFrames(t, worker.SocketPath, frames...)
	sent := time.Now()
	for _, f := range frames {
		if receipt := nextFrame(t, received); receipt["status"] != "received" || receipt["orig_msg_id"] != f.MsgID {
			t.Fatalf("receipt=%v want received for %s", receipt, f.MsgID)
		}
	}
	if elapsed := time.Since(sent); elapsed >= readDeadline {
		t.Fatalf("three receipts took %s against a sender that never closes", elapsed)
	}
	if reg.QueueCount(target.ID) != 3 {
		t.Fatalf("queue count=%d", reg.QueueCount(target.ID))
	}
}

func TestPeerMessageToAClaudeSessionIsStillQueuedAndReceived(t *testing.T) {
	regPath := filepath.Join(t.TempDir(), "registry.db")
	reg, err := registry.Open(regPath)
	if err != nil {
		t.Fatal(err)
	}
	defer reg.Close()
	target := surface.Session{ID: uuid.NewString(), Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Name: "reviewer", Status: surface.StatusIdle}
	if err := reg.RecordObservedSession(target); err != nil {
		t.Fatal(err)
	}
	socketDir := shortTempDir(t, "cp-socks-")
	senderSocket, received := listenAsSender(t, socketDir)
	worker, stop := startWorker(t, Config{Home: shortTempDir(t, "cp-home-"), RegistryPath: regPath, Session: target, SocketDir: socketDir})
	defer stop()
	id := uuid.NewString()
	sendFrames(t, worker.SocketPath, frame{MsgV: 1, MsgID: id, Type: "user", From: "uds:" + senderSocket, Message: mustJSON(messageBody{Role: "user", Content: "please rerun the build"})})
	receipt := nextFrame(t, received)
	if receipt["status"] != "received" || receipt["orig_msg_id"] != id {
		t.Fatalf("receipt=%v", receipt)
	}
	if reg.QueueCount(target.ID) != 1 {
		t.Fatalf("queue count=%d", reg.QueueCount(target.ID))
	}
}

func TestNoRouteNoticesStayBoundedAndOncePerSender(t *testing.T) {
	noRouteNotices.Lock()
	saved := noRouteNotices.sent
	noRouteNotices.sent = map[string]time.Time{}
	noRouteNotices.Unlock()
	t.Cleanup(func() {
		noRouteNotices.Lock()
		noRouteNotices.sent = saved
		noRouteNotices.Unlock()
	})
	now := time.Now()
	sender := func(i int) string { return "uds:/bounded-test/" + strconv.Itoa(i) + ".sock" }
	for i := 0; i < noRouteNoticeSenders+50; i++ {
		at := now.Add(time.Duration(i) * time.Millisecond)
		if told := takeNoRouteNotice(sender(i), at); told != (i < noRouteNoticeSenders) {
			t.Fatalf("sender %d told=%v on its first refusal", i, told)
		}
		if takeNoRouteNotice(sender(i), at) {
			t.Fatalf("sender %d was told twice within the interval", i)
		}
		noRouteNotices.Lock()
		size := len(noRouteNotices.sent)
		noRouteNotices.Unlock()
		if size > noRouteNoticeSenders {
			t.Fatalf("remembered %d senders, cap is %d", size, noRouteNoticeSenders)
		}
	}
	if takeNoRouteNotice(sender(0), now.Add(noRouteNoticeInterval/2)) {
		t.Fatal("a remembered sender was told again within its interval")
	}
	late := now.Add(noRouteNoticeInterval + time.Second)
	if !takeNoRouteNotice(sender(0), late) || takeNoRouteNotice(sender(0), late) {
		t.Fatal("a sender was not told exactly once after its interval passed")
	}
}

func TestAMessageATerminalClaudeHoldsIsHeldUntilClaudeReportsItExpired(t *testing.T) {
	home, regPath := shortTempDir(t, "cp-home-"), filepath.Join(t.TempDir(), "registry.db")
	sender := surface.Session{ID: "sender", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeHost, Name: "sender", Status: surface.StatusIdle}
	target := surface.Session{ID: "target", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Name: "target", Status: surface.StatusIdle}
	reg, err := registry.Open(regPath)
	if err != nil {
		t.Fatal(err)
	}
	defer reg.Close()
	for _, s := range []surface.Session{sender, target} {
		if err := reg.RecordObservedSession(s); err != nil {
			t.Fatal(err)
		}
	}
	intent, err := reg.RecordDeliveryIntent(registry.DeliveryIntentInput{SenderSessionID: sender.ID, TargetSessionID: target.ID, Message: "hello", Status: registry.DeliveryIntentSubmitted, Evidence: surface.EvidenceSubmitted})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := reg.MarkDeliveryIntentSent(intent.ID, intent.UUID, surface.EvidenceTransportAccepted); err != nil {
		t.Fatal(err)
	}
	r, _ := startWorker(t, Config{Home: home, RegistryPath: regPath, Session: sender, SocketDir: shortTempDir(t, "cp-socks-")})
	report := func(status string) *registry.Ask {
		t.Helper()
		conn, err := net.Dial("unix", r.SocketPath)
		if err != nil {
			t.Fatal(err)
		}
		receipt, _ := json.Marshal(map[string]any{"type": "control", "action": "peer_message_status", "status": status, "orig_msg_id": intent.UUID, "from": "uds:/tmp/cc-socks/1.sock"})
		if _, err := conn.Write(append(receipt, '\n')); err != nil {
			t.Fatal(err)
		}
		_ = conn.(*net.UnixConn).CloseWrite()
		_, _ = io.ReadAll(conn)
		conn.Close()
		ask, found, err := reg.DeliveryAskOf(intent.ID)
		if err != nil || !found {
			t.Fatalf("%s: no delivery ask (err=%v)", status, err)
		}
		return &ask
	}
	if ask := report("held"); !strings.HasSuffix(ask.Ref, ":held") || !strings.Contains(ask.Questions[0].Question, "approves it in that session's terminal") {
		t.Fatalf("ask = %+v, want the message held by Claude's cross-session policy, not delivered", ask)
	}
	if held, err := reg.DeliveryIntent(intent.ID); err != nil || held.Status != registry.DeliveryIntentHeld {
		t.Fatalf("intent = %+v err=%v, want it held", held, err)
	}
	if ask := report("expired"); !strings.HasSuffix(ask.Ref, ":failed") || !strings.Contains(ask.Questions[0].Question, "nobody approved") {
		t.Fatalf("ask = %+v, want the expired message as a failure", ask)
	}
}

func TestThePersonsPeerNamesThemByTheMessageElseTheirSetting(t *testing.T) {
	home, regPath := shortTempDir(t, "cp-home-"), filepath.Join(t.TempDir(), "registry.db")
	socketDir := shortTempDir(t, "cp-socks-")
	reg, err := registry.Open(regPath)
	if err != nil {
		t.Fatal(err)
	}
	if err := reg.SetPersonName("Ada Lovelace"); err != nil {
		t.Fatal(err)
	}
	person, err := reg.Session(surface.PersonSessionID)
	if err != nil {
		t.Fatal(err)
	}
	_ = reg.Close()
	worker, _ := startWorker(t, Config{Home: home, RegistryPath: regPath, Session: *person, SocketDir: socketDir})
	for _, test := range []struct{ named, want string }{{"", "Ada Lovelace"}, {"Ada at her Mac", "Ada at her Mac"}} {
		content := sendToFakeTarget(t, socketDir, func(target string) error {
			_, err := Send(surface.WithPersonName(context.Background(), test.named), worker.ControlPath, person.ID, target, "ship it")
			return err
		})
		if !strings.Contains(content, `from-session="`+surface.PeerUUID(person.Surface, person.ID)+`"`) || !strings.Contains(content, "\n"+test.want+" wrote this in Agenthail.") {
			t.Fatalf("named %q: content=%q", test.named, content)
		}
	}
}

func sendToFakeTarget(t *testing.T, socketDir string, send func(target string) error) string {
	t.Helper()
	child := exec.Command(os.Args[0], "-test.run=TestClaudePeerFakeTarget", "--")
	child.Env = append(os.Environ(), "CLAUDEPEER_TARGET_DIR="+socketDir)
	stdout, err := child.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := child.Start(); err != nil {
		t.Fatal(err)
	}
	defer func() { _ = child.Process.Kill(); _ = child.Wait() }()
	reader := bufio.NewReader(stdout)
	var target Ready
	readyLine, err := reader.ReadString('\n')
	if err != nil || json.Unmarshal([]byte(readyLine), &target) != nil {
		t.Fatalf("target ready=%q err=%v", readyLine, err)
	}
	if err := send(target.SocketPath); err != nil {
		t.Fatal(err)
	}
	line, _ := reader.ReadString('\n')
	var sent frame
	var body messageBody
	if err := json.Unmarshal([]byte(line), &sent); err != nil || json.Unmarshal(sent.Message, &body) != nil {
		t.Fatalf("invalid frame=%s: %v", line, err)
	}
	return body.Content
}

func TestAWorkerNamesItsSenderByTheAliasARepliesTo(t *testing.T) {
	s := surface.Session{ID: "aliased-sender", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Name: "a long working title", Status: surface.StatusIdle}
	alias := "reviewer-" + strings.Repeat("x", 80)
	listed, content := sendThroughWorker(t, context.Background(), s, alias)
	if listed != "agenthail/claude: @"+alias {
		t.Fatalf("peer name=%q", listed)
	}
	if !strings.Contains(content, `from-name="agenthail/claude: @`+alias+`"`) {
		t.Fatalf("content=%q", content)
	}
}

func TestThePersonIsNamedNotAddressedEvenWithAnAlias(t *testing.T) {
	person, _ := surface.AgenthailSender(surface.PersonSessionID, "")
	_, content := sendThroughWorker(t, surface.WithPersonName(context.Background(), "Ada Lovelace"), person, "me")
	if !strings.Contains(content, `from-name="agenthail/person: Ada Lovelace"`) {
		t.Fatalf("content=%q", content)
	}
}

// sendThroughWorker sends one message as s, holding alias, through a peer
// worker's control socket, and returns the name the worker lists and the
// envelope the target received.
func sendThroughWorker(t *testing.T, ctx context.Context, s surface.Session, alias string) (string, string) {
	t.Helper()
	home, regPath := shortTempDir(t, "cp-home-"), filepath.Join(t.TempDir(), "registry.db")
	socketDir := shortTempDir(t, "cp-socks-")
	reg, err := registry.Open(regPath)
	if err != nil {
		t.Fatal(err)
	}
	if err := reg.RecordObservedSession(s); err != nil {
		t.Fatal(err)
	}
	if err := reg.SetAlias(alias, s.ID); err != nil {
		t.Fatal(err)
	}
	_ = reg.Close()
	worker, _ := startWorker(t, Config{Home: home, RegistryPath: regPath, Session: s, SocketDir: socketDir})
	data, err := os.ReadFile(filepath.Join(surface.ClaudeConfigDir(home), "sessions", strconv.Itoa(worker.PID)+".json"))
	if err != nil {
		t.Fatal(err)
	}
	var record sessionRecord
	if err := json.Unmarshal(data, &record); err != nil {
		t.Fatal(err)
	}
	child := exec.Command(os.Args[0], "-test.run=TestClaudePeerFakeTarget", "--")
	child.Env = append(os.Environ(), "CLAUDEPEER_TARGET_DIR="+socketDir)
	stdout, err := child.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := child.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = child.Process.Kill(); _ = child.Wait() })
	reader := bufio.NewReader(stdout)
	var target Ready
	readyLine, err := reader.ReadString('\n')
	if err != nil {
		t.Fatal(err)
	}
	if err := json.Unmarshal([]byte(readyLine), &target); err != nil {
		t.Fatal(err)
	}
	if _, err := Send(ctx, worker.ControlPath, s.ID, target.SocketPath, "ready for review"); err != nil {
		t.Fatal(err)
	}
	line, _ := reader.ReadString('\n')
	var sent frame
	var body messageBody
	if err := json.Unmarshal([]byte(line), &sent); err != nil || json.Unmarshal(sent.Message, &body) != nil {
		t.Fatalf("invalid frame=%s: %v", line, err)
	}
	return record.Name, body.Content
}

func TestClaudeGuardDropsAreRecordedWithTheirReason(t *testing.T) {
	home, regPath := shortTempDir(t, "cp-home-"), filepath.Join(t.TempDir(), "registry.db")
	sender := surface.Session{ID: "sender", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Name: "sender", Status: surface.StatusIdle}
	target := surface.Session{ID: "target", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeHost, Name: "target", Status: surface.StatusIdle}
	reg, err := registry.Open(regPath)
	if err != nil {
		t.Fatal(err)
	}
	defer reg.Close()
	for _, s := range []surface.Session{sender, target} {
		if err := reg.RecordObservedSession(s); err != nil {
			t.Fatal(err)
		}
	}
	send := func(message string) *registry.DeliveryIntent {
		intent, err := reg.RecordDeliveryIntent(registry.DeliveryIntentInput{SenderSessionID: sender.ID, TargetSessionID: target.ID, Message: message, Status: registry.DeliveryIntentSubmitted, Evidence: surface.EvidenceSubmitted})
		if err != nil {
			t.Fatal(err)
		}
		if _, err := reg.MarkDeliveryIntentSent(intent.ID, intent.UUID, surface.EvidenceTransportAccepted); err != nil {
			t.Fatal(err)
		}
		return intent
	}
	r, _ := startWorker(t, Config{Home: home, RegistryPath: regPath, Session: sender, SocketDir: shortTempDir(t, "cp-socks-")})
	report := func(fields map[string]any) {
		t.Helper()
		conn, err := net.Dial("unix", r.SocketPath)
		if err != nil {
			t.Fatal(err)
		}
		frame := map[string]any{"type": "control", "action": "peer_message_status", "status": "dropped", "from": "uds:/tmp/cc-socks/1.sock"}
		for k, v := range fields {
			frame[k] = v
		}
		data, _ := json.Marshal(frame)
		if _, err := conn.Write(append(data, '\n')); err != nil {
			t.Fatal(err)
		}
		_ = conn.(*net.UnixConn).CloseWrite()
		_, _ = io.ReadAll(conn)
		conn.Close()
	}

	t.Run("a repeat of the sender's previous message fails without an ask", func(t *testing.T) {
		first, repeat := send("say hello after adopt"), send("say hello after adopt")
		report(map[string]any{"orig_msg_id": repeat.UUID, "drop_reason": "duplicate", "dropped_msg_ids": []string{}})
		got, err := reg.DeliveryIntent(repeat.ID)
		if err != nil || got.Status != registry.DeliveryIntentFailed || got.Failure != registry.PeerRepeatFailure {
			t.Fatalf("repeat = %+v err=%v, want it failed as a repeat", got, err)
		}
		if got, err := reg.DeliveryIntent(first.ID); err != nil || got.Status == registry.DeliveryIntentFailed {
			t.Fatalf("first = %+v err=%v, want it untouched", got, err)
		}
		if ask, found, err := reg.DeliveryAskOf(repeat.ID); err != nil || found {
			t.Fatalf("ask = %+v found=%v err=%v, want none for a repeat", ask, found, err)
		}
	})

	t.Run("every message a batched receipt lists fails with its reason", func(t *testing.T) {
		a, b := send("one"), send("two")
		report(map[string]any{"orig_msg_id": b.UUID, "drop_reason": "rate-limited", "dropped_msg_ids": []string{a.UUID, b.UUID}})
		for _, intent := range []*registry.DeliveryIntent{a, b} {
			ask, found, err := reg.DeliveryAskOf(intent.ID)
			if err != nil || !found || !strings.Contains(ask.Questions[0].Question, "more messages in a short time") {
				t.Fatalf("ask for %d = %+v found=%v err=%v, want the rate limit as a failure", intent.ID, ask, found, err)
			}
		}
	})
}

func stoppableWorker(t *testing.T) (*registry.Registry, Ready, func()) {
	t.Helper()
	home, regPath := shortTempDir(t, "cp-home-"), filepath.Join(t.TempDir(), "registry.db")
	s := surface.Session{ID: "operator", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Cwd: "/tmp/project", Status: surface.StatusIdle}
	reg, err := registry.Open(regPath)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { reg.Close() })
	if err := reg.RecordObservedSession(s); err != nil {
		t.Fatal(err)
	}
	worker, stop := startWorker(t, Config{Home: home, RegistryPath: regPath, Session: s, SocketDir: shortTempDir(t, "cp-socks-")})
	return reg, worker, stop
}

func openTo(t *testing.T, path string) net.Conn {
	t.Helper()
	conn, err := net.Dial("unix", path)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { conn.Close() })
	return conn
}

func messageTo(worker Ready) frame {
	return frame{MsgV: 1, MsgID: uuid.New().String(), Type: "user", From: "uds:" + worker.SocketPath, Message: mustJSON(messageBody{Role: "user", Content: "hello"})}
}

func TestAStoppingWorkerTakesAMessageStillArriving(t *testing.T) {
	defer func(grace time.Duration) { stopReadGrace = grace }(stopReadGrace)
	stopReadGrace = 20 * time.Second
	reg, worker, stop := stoppableWorker(t)
	message, _ := json.Marshal(messageTo(worker))
	arriving := openTo(t, worker.SocketPath)
	if _, err := arriving.Write(message[:20]); err != nil {
		t.Fatal(err)
	}
	// Connections are taken in order, so once this one is answered the first is open too.
	sendFrames(t, worker.SocketPath, messageTo(worker))
	stopped := make(chan struct{})
	go func() {
		defer close(stopped)
		stop()
	}()
	select {
	case <-stopped:
		t.Error("the worker stopped with a message half read")
	case <-time.After(100 * time.Millisecond):
	}
	_, _ = arriving.Write(append(message[20:], '\n'))
	arriving.Close()
	<-stopped
	if got := reg.QueueCount("operator"); got != 2 {
		t.Fatalf("queued %d messages, want the one before the stop and the one arriving during it", got)
	}
}

func TestAStoppingWorkerDoesNotWaitOutASilentConnection(t *testing.T) {
	_, worker, stop := stoppableWorker(t)
	openTo(t, worker.SocketPath)
	openTo(t, worker.ControlPath)
	sendFrames(t, worker.SocketPath, messageTo(worker))
	began := time.Now()
	stop()
	if took := time.Since(began); took > firstLineDeadline-500*time.Millisecond {
		t.Fatalf("the worker took %s to stop", took)
	}
}
