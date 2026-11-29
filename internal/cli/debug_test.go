package cli

import (
	"errors"
	"io"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/daemonctl"
)

func serveFakeDebugSocket(t *testing.T, handler http.HandlerFunc) {
	t.Helper()
	home, err := os.MkdirTemp("/tmp", "ah-debug-cli-")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { os.RemoveAll(home) })
	t.Setenv("HOME", home)
	if err := os.MkdirAll(filepath.Dir(daemonctl.DebugSocketPath()), 0700); err != nil {
		t.Fatal(err)
	}
	listener, err := net.Listen("unix", daemonctl.DebugSocketPath())
	if err != nil {
		t.Fatal(err)
	}
	server := &http.Server{Handler: handler}
	go server.Serve(listener)
	t.Cleanup(func() { server.Close() })
}

func TestDebugHeapWritesEachProfileTheDaemonServes(t *testing.T) {
	serveFakeDebugSocket(t, func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/memstats" {
			w.Write([]byte(`{"HeapSys":1}`))
			return
		}
		w.Write([]byte("profile:" + strings.TrimPrefix(r.URL.Path, "/profiles/")))
	})
	dir := filepath.Join(t.TempDir(), "profiles")
	app := &App{catalogDaemonRunning: func() bool { return true }}
	output, err := captureStdout(t, func() error { return app.Run([]string{"debug", "heap", dir}) })
	if err != nil {
		t.Fatal(err)
	}
	paths := strings.Fields(output)
	if len(paths) != 1+len(daemonapi.DebugProfiles) {
		t.Fatalf("output=%q", output)
	}
	if !strings.HasPrefix(filepath.Base(paths[0]), "memstats-") || !strings.HasSuffix(paths[0], ".json") {
		t.Fatalf("memory statistics written to %s, before the profiles", paths[0])
	}
	if data, err := os.ReadFile(paths[0]); err != nil || string(data) != `{"HeapSys":1}` {
		t.Fatalf("memstats: %q %v", data, err)
	}
	for index, name := range daemonapi.DebugProfiles {
		path := paths[index+1]
		if filepath.Dir(path) != dir || !strings.HasPrefix(filepath.Base(path), name+"-") || !strings.HasSuffix(path, ".pb.gz") {
			t.Fatalf("%s written to %s", name, path)
		}
		data, err := os.ReadFile(path)
		if err != nil || string(data) != "profile:"+name {
			t.Fatalf("%s: %q %v", name, data, err)
		}
		if info, _ := os.Stat(path); info.Mode().Perm() != 0600 {
			t.Fatalf("%s mode %v", name, info.Mode().Perm())
		}
	}
}

func TestDebugHeapReportsADaemonError(t *testing.T) {
	serveFakeDebugSocket(t, func(w http.ResponseWriter, r *http.Request) {
		http.Error(w, "no profile", http.StatusInternalServerError)
	})
	dir := t.TempDir()
	app := &App{catalogDaemonRunning: func() bool { return true }}
	if err := app.Run([]string{"debug", "heap", dir}); err == nil || !strings.Contains(err.Error(), "no profile") {
		t.Fatalf("err=%v", err)
	}
	if entries, _ := os.ReadDir(dir); len(entries) != 0 {
		t.Fatalf("a failed profile left files: %v", entries)
	}
}

func TestDebugHeapTreatsAFlagAsAUsageErrorNotADirectory(t *testing.T) {
	serveFakeDebugSocket(t, func(w http.ResponseWriter, r *http.Request) {
		t.Errorf("a flag reached the daemon: %s", r.URL.Path)
	})
	t.Chdir(t.TempDir())
	app := &App{catalogDaemonRunning: func() bool { return true }}
	if output, err := captureStdout(t, func() error { return app.Run([]string{"debug", "heap", "--help"}) }); err != nil || !strings.Contains(output, "debug heap <dir>") {
		t.Fatalf("--help: output=%q err=%v", output, err)
	}
	if err := app.Run([]string{"debug", "heap", "-h"}); err == nil || !strings.Contains(err.Error(), "usage") {
		t.Fatalf("-h: err=%v", err)
	}
	for _, flag := range []string{"--help", "-h"} {
		if _, err := os.Stat(flag); !os.IsNotExist(err) {
			t.Fatalf("%s left a directory: %v", flag, err)
		}
	}
}

func TestDebugHeapNeedsARunningDaemon(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	app := &App{catalogDaemonRunning: func() bool { return false }}
	if err := app.Run([]string{"debug", "heap", t.TempDir()}); err == nil || !strings.Contains(err.Error(), "not running") {
		t.Fatalf("err=%v", err)
	}
}

type failingClose struct{ *os.File }

func (f failingClose) Close() error {
	f.File.Close()
	return errors.New("flush failed")
}

func TestDebugHeapRemovesAProfileThatFailsToClose(t *testing.T) {
	serveFakeDebugSocket(t, func(w http.ResponseWriter, r *http.Request) { w.Write([]byte("profile")) })
	create := createProfileFile
	createProfileFile = func(path string) (io.WriteCloser, error) {
		file, err := create(path)
		if err != nil {
			return nil, err
		}
		return failingClose{file.(*os.File)}, nil
	}
	t.Cleanup(func() { createProfileFile = create })
	dir := t.TempDir()
	app := &App{catalogDaemonRunning: func() bool { return true }}
	if err := app.Run([]string{"debug", "heap", dir}); err == nil || !strings.Contains(err.Error(), "flush failed") {
		t.Fatalf("err=%v", err)
	}
	if entries, _ := os.ReadDir(dir); len(entries) != 0 {
		t.Fatalf("a profile that failed to close was left: %v", entries)
	}
}

func TestDebugCPUAsksTheDaemonForTheRequestedSeconds(t *testing.T) {
	var asked []string
	serveFakeDebugSocket(t, func(w http.ResponseWriter, r *http.Request) {
		asked = append(asked, r.URL.String())
		w.Write([]byte("cpu profile"))
	})
	dir := t.TempDir()
	app := &App{catalogDaemonRunning: func() bool { return true }}
	for _, args := range [][]string{{"debug", "cpu", dir}, {"debug", "cpu", dir, "5"}} {
		output, err := captureStdout(t, func() error { return app.Run(args) })
		if err != nil {
			t.Fatal(err)
		}
		path := strings.TrimSpace(output)
		if filepath.Dir(path) != dir || !strings.HasPrefix(filepath.Base(path), "cpu-") || !strings.HasSuffix(path, ".pb.gz") {
			t.Fatalf("written to %q", path)
		}
		if data, err := os.ReadFile(path); err != nil || string(data) != "cpu profile" {
			t.Fatalf("%q %v", data, err)
		}
		os.Remove(path)
	}
	if strings.Join(asked, " ") != "/profiles/cpu?seconds=30 /profiles/cpu?seconds=5" {
		t.Fatalf("asked %v", asked)
	}
	for _, bad := range []string{"0", "301", "soon"} {
		if err := app.Run([]string{"debug", "cpu", dir, bad}); err == nil || !strings.Contains(err.Error(), "seconds") {
			t.Fatalf("%s: err=%v", bad, err)
		}
	}
	if len(asked) != 2 {
		t.Fatalf("a bad duration reached the daemon: %v", asked)
	}
}
