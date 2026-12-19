package surface

import (
	"os"
	"os/exec"
	"slices"
	"testing"

	"github.com/zm2231/agenthail/internal/buildtrack"
)

func TestAgentEnvDropsTheLaunchersCallerIdentity(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	env := AgentEnv([]string{"PATH=/bin", "CLAUDE_CODE_SESSION_ID=parent", "CLAUDE_CODE_BRIDGE_SESSION_ID=session_parent", "CLAUDE_CODE_MESSAGING_SOCKET=/tmp/parent.sock", "CLAUDE_CODE_MESSAGING_TOKEN=secret", "CODEX_THREAD_ID=thread", "AGENTHAIL_SESSION_ID=pinned", "CLAUDE_CODE_SESSION_ID_EXTRA=kept"})
	if !slices.Equal(env, []string{"PATH=/bin", "CLAUDE_CODE_SESSION_ID_EXTRA=kept"}) {
		t.Fatalf("env=%v", env)
	}
}

func TestAgentEnvArgvClearsCallerIdentityUnderAnotherEnvironment(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	argv := AgentEnvArgv([]string{"/bin/sh", "-c", `printf '%s|%s|%s|%s' "$AGENTHAIL_SESSION_ID" "$CLAUDE_CODE_SESSION_ID" "$CODEX_THREAD_ID" "$KEEP"`})
	command := exec.Command(argv[0], argv[1:]...)
	command.Env = []string{"PATH=/usr/bin:/bin", "AGENTHAIL_SESSION_ID=launcher", "CLAUDE_CODE_SESSION_ID=launcher-conversation", "CODEX_THREAD_ID=launcher-thread", "KEEP=kept"}
	out, err := command.Output()
	if err != nil || string(out) != "|||kept" {
		t.Fatalf("out=%q err=%v", out, err)
	}
}

func TestAgentsStartWithTheRustBuildWrapper(t *testing.T) {
	home := t.TempDir()
	t.Setenv("HOME", home)
	t.Setenv("RUSTC_WRAPPER", "sccache")
	if err := buildtrack.Install(home, os.Args[0]); err != nil {
		t.Fatal(err)
	}
	wrapper := buildtrack.WrapperPath(home)
	env := AgentEnv([]string{"PATH=/bin", "RUSTC_WRAPPER=sccache"})
	if !slices.Equal(env, []string{"PATH=/bin", "RUSTC_WRAPPER=" + wrapper, "AGENTHAIL_RUSTC_WRAPPER_NEXT=sccache"}) {
		t.Fatalf("env=%v", env)
	}
	argv := AgentEnvArgv([]string{"/bin/sh", "-c", `printf '%s|%s' "$RUSTC_WRAPPER" "$AGENTHAIL_RUSTC_WRAPPER_NEXT"`})
	command := exec.Command(argv[0], argv[1:]...)
	command.Env = []string{"PATH=/usr/bin:/bin", "RUSTC_WRAPPER=other", "AGENTHAIL_RUSTC_WRAPPER_NEXT=stale"}
	out, err := command.Output()
	if err != nil || string(out) != wrapper+"|sccache" {
		t.Fatalf("out=%q err=%v", out, err)
	}
}
