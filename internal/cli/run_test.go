package cli

import (
	"encoding/json"
	"errors"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"testing"

	"github.com/zm2231/agenthail/internal/daemonapi"
)

type runScope struct {
	mu    sync.Mutex
	asked []runRequest
	log   string
	lists int
}

func (s *runScope) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	var scope daemonapi.ScopeRequest
	_ = json.NewDecoder(r.Body).Decode(&scope)
	var request runRequest
	_ = json.Unmarshal(scope.Run, &request)
	s.mu.Lock()
	defer s.mu.Unlock()
	s.asked = append(s.asked, request)
	w.Header().Set("Content-Type", "application/json")
	launch := map[string]any{"id": "run-1", "name": "make", "kind": "process", "state": "running", "until": "settled", "pid": 42, "log": s.log}
	if request.Op == "list" {
		s.lists++
		if s.lists > 1 {
			launch["state"], launch["exitCode"] = "exited", 3
			_ = os.WriteFile(s.log, []byte("compiling\nerror: it broke\n"), 0o600)
		}
		_ = json.NewEncoder(w).Encode(map[string]any{"launches": []any{launch}})
		return
	}
	_ = json.NewEncoder(w).Encode(map[string]any{"launch": launch, "env": map[string]string{"PORT": "24000"}})
}

func TestRunWaitFollowsTheBuildsOutputAndExitsWithItsCode(t *testing.T) {
	server := &runScope{log: filepath.Join(t.TempDir(), "run-1.log")}
	if err := os.WriteFile(server.log, []byte("compiling\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	app, _ := scopedFixture(t, &scopeServer{})
	daemonAt(t, app, server)
	t.Setenv("AGENTHAIL_SESSION_ID", "worker")
	cwd, _ := os.Getwd()

	out, err := captureStdout(t, func() error { return app.Run([]string{"run", "--wait", "--until", "turn", "--", "make", "-j8"}) })
	var code ExitCode
	if !errors.As(err, &code) || code != 3 {
		t.Fatalf("exit = %v, want the build's 3", err)
	}
	if out != "compiling\nerror: it broke\n" {
		t.Fatalf("stdout = %q", out)
	}
	started := server.asked[0]
	if started.Op != "start" || started.Until != "turn" || !slices.Equal(started.Argv, []string{"make", "-j8"}) || started.Cwd != cwd || !slices.ContainsFunc(started.Env, func(entry string) bool { return strings.HasPrefix(entry, "PATH=") }) {
		t.Fatalf("start asked %+v", started)
	}
}

func TestRunComposeSendsItsArgumentsAndTheTerminalCannotRun(t *testing.T) {
	server := &runScope{log: filepath.Join(t.TempDir(), "run-1.log")}
	app, _ := scopedFixture(t, &scopeServer{})
	daemonAt(t, app, server)
	t.Setenv("AGENTHAIL_SESSION_ID", "")
	if err := app.Run([]string{"run", "--", "npm", "run", "dev"}); err == nil || !strings.Contains(err.Error(), "agent session") {
		t.Fatalf("the person's terminal ran a launch: %v", err)
	}
	t.Setenv("AGENTHAIL_SESSION_ID", "worker")
	if _, err := captureStdout(t, func() error {
		return app.Run([]string{"run", "--name", "db", "compose", "-f", "compose.yaml", "up", "--build"})
	}); err != nil {
		t.Fatal(err)
	}
	if got := server.asked[0]; got.Name != "db" || !slices.Equal(got.Compose, []string{"-f", "compose.yaml", "up", "--build"}) || got.Argv != nil {
		t.Fatalf("compose asked %+v", got)
	}
}
