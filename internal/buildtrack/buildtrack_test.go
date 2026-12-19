package buildtrack

import (
	"bufio"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/zm2231/agenthail/internal/testkit"
)

func TestMain(m *testing.M) {
	if os.Getenv("BUILDTRACK_TEST_WRAPPER") == "1" {
		fmt.Fprintln(os.Stderr, RunWrapper(os.Getenv("HOME"), os.Args[1:]))
		os.Exit(1)
	}
	os.Exit(testkit.RunInOwnHome(m.Run))
}

func installed(t *testing.T) string {
	t.Helper()
	home := t.TempDir()
	if err := Install(home, os.Args[0]); err != nil {
		t.Fatal(err)
	}
	if err := Install(home, os.Args[0]); err != nil {
		t.Fatalf("installing again: %v", err)
	}
	return home
}

func value(env []string, name string) (string, bool) {
	for _, entry := range env {
		if v, ok := strings.CutPrefix(entry, name+"="); ok {
			return v, true
		}
	}
	return "", false
}

func TestEnvLeavesEnvAloneUntilTheWrapperIsInstalled(t *testing.T) {
	env := []string{"PATH=/bin", "RUSTC_WRAPPER=sccache"}
	if got := Env(env, t.TempDir()); !slices.Equal(got, env) {
		t.Fatalf("env=%v", got)
	}
}

func TestEnvSetsTheWrapperAndKeepsTheOneItReplaces(t *testing.T) {
	home := installed(t)
	wrapper := WrapperPath(home)
	cargoHome := filepath.Join(home, "cargo")
	if err := os.MkdirAll(cargoHome, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(cargoHome, "config.toml"), []byte("[build]\nrustc-wrapper = \"bin/cache-wrapper\"\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	for _, c := range []struct {
		name string
		env  []string
		next string
	}{
		{"none", []string{"PATH=/bin"}, ""},
		{"from env", []string{"RUSTC_WRAPPER=sccache", "AGENTHAIL_RUSTC_WRAPPER_NEXT=stale"}, "sccache"},
		{"turned off in env", []string{"RUSTC_WRAPPER=", "CARGO_HOME=" + cargoHome}, ""},
		{"from cargo config", []string{"CARGO_HOME=" + cargoHome}, filepath.Join(home, "bin/cache-wrapper")},
	} {
		env := Env(c.env, home)
		if got, _ := value(env, "RUSTC_WRAPPER"); got != wrapper {
			t.Errorf("%s: RUSTC_WRAPPER=%q", c.name, got)
		}
		if got, _ := value(env, "AGENTHAIL_RUSTC_WRAPPER_NEXT"); got != c.next {
			t.Errorf("%s: next=%q, want %q", c.name, got, c.next)
		}
	}
	already := []string{"RUSTC_WRAPPER=" + wrapper, "AGENTHAIL_RUSTC_WRAPPER_NEXT=sccache"}
	if got := Env(already, home); !slices.Equal(got, already) {
		t.Fatalf("wrapped twice: %v", got)
	}
	args := EnvArgs(already, home)
	if !slices.Equal(args, []string{"-u", "AGENTHAIL_RUSTC_WRAPPER_NEXT", "RUSTC_WRAPPER=" + wrapper, "AGENTHAIL_RUSTC_WRAPPER_NEXT=sccache"}) {
		t.Fatalf("env args=%v", args)
	}
}

type run struct {
	home   string
	called string
	exit   int
}

func runWrapper(t *testing.T, home string, extraEnv []string, args ...string) run {
	t.Helper()
	dir := t.TempDir()
	called := filepath.Join(dir, "called")
	fake := filepath.Join(dir, "rustc")
	if err := os.WriteFile(fake, []byte("#!/bin/sh\nprintf '%s\\n' \"$0\" \"$@\" > \""+called+"\"\nexit 7\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	cmd := exec.Command(os.Args[0], append([]string{fake}, args...)...)
	cmd.Env = append([]string{"BUILDTRACK_TEST_WRAPPER=1", "HOME=" + home, "PATH=/usr/bin:/bin"}, extraEnv...)
	err := cmd.Run()
	var exit *exec.ExitError
	if !errors.As(err, &exit) {
		t.Fatalf("wrapper: %v", err)
	}
	out, _ := os.ReadFile(called)
	return run{home: home, called: string(out), exit: exit.ExitCode()}
}

func units(t *testing.T, home string) []Unit {
	t.Helper()
	files, _ := filepath.Glob(filepath.Join(RecordDir(home), "*.jsonl"))
	var out []Unit
	for _, name := range files {
		file, err := os.Open(name)
		if err != nil {
			t.Fatal(err)
		}
		scanner := bufio.NewScanner(file)
		for scanner.Scan() {
			var unit Unit
			if err := json.Unmarshal(scanner.Bytes(), &unit); err != nil {
				t.Fatalf("%s: %v", scanner.Text(), err)
			}
			out = append(out, unit)
		}
		file.Close()
	}
	return out
}

func TestWrapperRecordsTheUnitAndBecomesTheCompiler(t *testing.T) {
	home := t.TempDir()
	args := []string{"--crate-name", "serde", "--edition=2021", "src/lib.rs", "--crate-type", "lib", "--emit=dep-info,metadata,link",
		"-C", "embed-bitcode=no", "--cfg", `feature="derive"`, "--cfg", `feature="std"`, "-C", "metadata=0a1b2c", "-C", "extra-filename=-0a1b2c3d",
		"--out-dir", "/work/target/debug/deps", "-Cincremental=/work/target/debug/incremental", "--target", "aarch64-apple-darwin", "-L", "dependency=/work/target/debug/deps"}
	r := runWrapper(t, home, []string{"CLAUDE_CODE_SESSION_ID=conversation", "CARGO_PKG_NAME=serde", "CARGO_PKG_VERSION=1.0.0"}, args...)
	if r.exit != 7 {
		t.Fatalf("exit=%d, want the compiler's 7", r.exit)
	}
	if got := strings.Split(strings.TrimSpace(r.called), "\n")[1:]; !slices.Equal(got, args) {
		t.Fatalf("compiler got %q", got)
	}
	recorded := units(t, home)
	if len(recorded) != 1 {
		t.Fatalf("units=%v", recorded)
	}
	u := recorded[0]
	if u.Crate != "serde" || !slices.Equal(u.CrateTypes, []string{"lib"}) || !slices.Equal(u.Features, []string{"derive", "std"}) ||
		u.Metadata != "0a1b2c" || u.Hash != "0a1b2c3d" || u.OutDir != "/work/target/debug/deps" || u.Incremental != "/work/target/debug/incremental" ||
		u.Target != "aarch64-apple-darwin" || u.Source != "src/lib.rs" || u.Session != "conversation" || u.Surface != "claude" ||
		u.Package != "serde" || u.Version != "1.0.0" || u.At == 0 || u.Test || u.CargoPid != os.Getpid() {
		t.Fatalf("unit=%+v", u)
	}
}

func TestWrapperRunsTheNextWrapperAndSkipsProbes(t *testing.T) {
	home := t.TempDir()
	next := filepath.Join(t.TempDir(), "next")
	if err := os.WriteFile(next, []byte("#!/bin/sh\nexec \"$@\"\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	r := runWrapper(t, home, []string{"AGENTHAIL_RUSTC_WRAPPER_NEXT=" + next}, "-vV")
	if r.exit != 7 || !strings.HasSuffix(strings.TrimSpace(r.called), "\n-vV") {
		t.Fatalf("exit=%d called=%q", r.exit, r.called)
	}
	if got := units(t, home); len(got) != 0 {
		t.Fatalf("a probe was recorded: %v", got)
	}
}

func TestWrapperStillCompilesWhenItCannotRecord(t *testing.T) {
	home := t.TempDir()
	if err := os.WriteFile(filepath.Join(home, ".agenthail"), nil, 0o600); err != nil {
		t.Fatal(err)
	}
	r := runWrapper(t, home, nil, "--crate-name", "app", "--out-dir", "/work/target/debug/deps", "src/main.rs")
	if r.exit != 7 || r.called == "" {
		t.Fatalf("exit=%d called=%q", r.exit, r.called)
	}
}

func TestEnvSkipsAWrapperLinkWhoseBinaryIsGone(t *testing.T) {
	home := t.TempDir()
	if err := Install(home, filepath.Join(home, "removed-agenthail")); err != nil {
		t.Fatal(err)
	}
	env := []string{"PATH=/bin"}
	if got := Env(env, home); !slices.Equal(got, env) {
		t.Fatalf("env=%v", got)
	}
}
