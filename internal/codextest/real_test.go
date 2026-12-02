package codextest

import (
	"bytes"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"syscall"
	"testing"
	"time"
)

const holdRealEnv = "CODEXTEST_HOLD_REAL"

func TestARealAppServerEndsWithATestProcessKilledBeforeItsCleanup(t *testing.T) {
	if ready := os.Getenv(holdRealEnv); ready != "" {
		real := StartReal(t, &MockModel{})
		if err := os.WriteFile(ready, []byte(real.Socket()), 0o600); err != nil {
			t.Fatal(err)
		}
		time.Sleep(time.Hour)
		return
	}
	ready := filepath.Join(t.TempDir(), "ready")
	var output bytes.Buffer
	holder := exec.Command(os.Args[0], "-test.run=^TestARealAppServerEndsWithATestProcessKilledBeforeItsCleanup$", "-test.v")
	holder.Env = append(os.Environ(), holdRealEnv+"="+ready)
	holder.Stdout, holder.Stderr = &output, &output
	if err := holder.Start(); err != nil {
		t.Fatal(err)
	}
	exited := make(chan struct{})
	go func() { _ = holder.Wait(); close(exited) }()
	t.Cleanup(func() { _ = holder.Process.Kill(); <-exited })

	var socket string
	for deadline := time.Now().Add(30 * time.Second); socket == ""; time.Sleep(50 * time.Millisecond) {
		select {
		case <-exited:
			if strings.Contains(output.String(), "--- SKIP") {
				t.Skip(strings.TrimSpace(output.String()))
			}
			t.Fatalf("the test process exited before its app-server was ready:\n%s", output.String())
		default:
		}
		if time.Now().After(deadline) {
			t.Fatalf("the app-server was not ready:\n%s", output.String())
		}
		data, _ := os.ReadFile(ready)
		socket = string(data)
	}
	if !listening(socket) {
		t.Fatal("the app-server does not accept connections while its test runs")
	}

	_ = holder.Process.Signal(syscall.SIGKILL)
	<-exited
	for deadline := time.Now().Add(10 * time.Second); listening(socket); time.Sleep(50 * time.Millisecond) {
		if time.Now().After(deadline) {
			t.Fatalf("the app-server on %s outlived the test process that started it", socket)
		}
	}
}

func listening(socket string) bool {
	conn, err := net.DialTimeout("unix", socket, time.Second)
	if err != nil {
		return false
	}
	_ = conn.Close()
	return true
}
