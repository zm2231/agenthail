package peerproc

import (
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"testing"
)

func TestTheAuditTokenPicksOutOnlyAPeerWhoseCodeMeetsTheRequirement(t *testing.T) {
	dir, err := os.MkdirTemp("", "signed")
	if err != nil {
		t.Fatal(err)
	}
	defer os.RemoveAll(dir)
	path := filepath.Join(dir, "s")
	listener, err := net.Listen("unix", path)
	if err != nil {
		t.Fatal(err)
	}
	defer listener.Close()
	peerOn := func(t *testing.T) Peer {
		t.Helper()
		conn, err := listener.Accept()
		if err != nil {
			t.Fatal(err)
		}
		t.Cleanup(func() { conn.Close() })
		peer, err := Of(conn)
		if err != nil {
			t.Fatal(err)
		}
		return peer
	}

	nc := exec.Command("/usr/bin/nc", "-U", path)
	stdin, err := nc.StdinPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := nc.Start(); err != nil {
		t.Fatal(err)
	}
	apple := peerOn(t)
	if signed, err := Signed(apple.Token, "anchor apple"); err != nil || !signed {
		t.Fatalf("Apple's own nc: signed=%v err=%v, want it to meet anchor apple", signed, err)
	}
	if signed, err := Signed(apple.Token, `anchor apple generic and identifier "com.agenthail.app" and certificate leaf[subject.OU] = "AAAAAAAAAA"`); err != nil || signed {
		t.Fatalf("Apple's own nc met the app's requirement: signed=%v err=%v", signed, err)
	}

	dialed, err := net.Dial("unix", path)
	if err != nil {
		t.Fatal(err)
	}
	defer dialed.Close()
	self := peerOn(t)
	if signed, err := Signed(self.Token, "anchor apple"); err != nil || signed {
		t.Fatalf("this test binary: signed=%v err=%v, want it refused", signed, err)
	}

	stdin.Close()
	_ = nc.Process.Kill()
	_ = nc.Wait()
	if signed, _ := Signed(apple.Token, "anchor apple"); signed {
		t.Fatal("a token still passed after its process exited, so a later process could take its place")
	}
}
