package claudesurface

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/zm2231/agenthail/internal/claudehost/claudehosttest"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/surfacetest"
	"github.com/zm2231/agenthail/internal/testkit"
)

func TestAStartedClaudeHostConversationCarriesItsClaimedCredential(t *testing.T) {
	t.Setenv("CLAUDE_CONFIG_DIR", "")
	host := claudehosttest.New(t, "")
	host.Start(t)
	c := surfacetest.InDaemon(NewClaude(nil, host.Home))
	credentials := &surfacetest.FakeCredentials{}
	c.SetMCPCredentials(credentials)
	session, _, err := c.StartSession(context.Background(), surface.SessionStartOptions{Cwd: host.Cwd, Message: "hello"})
	if err != nil {
		t.Fatal(err)
	}
	spawns := host.Spawns(t, session.ID)
	if len(spawns) != 1 {
		t.Fatalf("spawns=%d", len(spawns))
	}
	attached := host.Attached(t, session.ID)
	bearer := len(attached) == 1 && attached[0].PID == spawns[0].PID && strings.HasPrefix(attached[0].Bearer, "ahs_pending") && !strings.Contains(strings.Join(spawns[0].Argv, " "), attached[0].Bearer)
	allowed := slices.Contains(spawns[0].Argv, "mcp__agenthail") || slices.Contains(spawns[0].Argv, "--allowedTools=mcp__agenthail")
	if !bearer || !allowed {
		t.Fatalf("pending bearer passed=%v, agenthail tools allowed=%v", bearer, allowed)
	}
	if len(credentials.Claims) != 1 || credentials.Claims[0] != "ref-1="+session.ID {
		t.Fatalf("claims=%v", credentials.Claims)
	}
}

func TestACheckerOpensWithoutTheAgenthailServer(t *testing.T) {
	t.Setenv("CLAUDE_CONFIG_DIR", "")
	host := claudehosttest.New(t, "")
	host.Start(t)
	c := surfacetest.InDaemon(NewClaude(nil, host.Home))
	credentials := &surfacetest.FakeCredentials{}
	c.SetMCPCredentials(credentials)
	run := uuid.NewString()
	if _, err := c.StartChecker(context.Background(), surface.CheckerStart{Run: run, Token: "run-secret", Cwd: host.Cwd, Message: "check"}); err != nil {
		t.Fatal(err)
	}
	if spawns := host.Spawns(t, run); len(spawns) != 1 || len(host.Attached(t, run)) != 0 || len(credentials.Claims) != 0 {
		t.Fatalf("checker spawns=%d claims=%d, a checker must not get the agenthail server", len(spawns), len(credentials.Claims))
	}
}

func TestAResumedClaudeConversationKeepsRotatesOrClaimsItsCredential(t *testing.T) {
	ctx := context.Background()
	held := &surfacetest.FakeCredentials{LiveTokens: map[string]string{"c": "ahs_live"}}
	if token, err := claudeHostToken(ctx, held, "c", true); err != nil || token != "ahs_live" || held.Rotations != 0 {
		t.Fatalf("err=%v rotations=%d, the held token was not reused", err, held.Rotations)
	}
	registered := &surfacetest.FakeCredentials{}
	if token, err := claudeHostToken(ctx, registered, "c", true); err != nil || token != "ahs_rotated" || len(registered.Claims) != 0 {
		t.Fatalf("err=%v claims=%d, the credential was not rotated", err, len(registered.Claims))
	}
	unregistered := &surfacetest.FakeCredentials{RotateErr: errors.New("session c: not found")}
	if token, err := claudeHostToken(ctx, unregistered, "c", true); err != nil || token != "ahs_pending" || len(unregistered.Claims) != 1 {
		t.Fatalf("err=%v claims=%d, no pending credential was claimed", err, len(unregistered.Claims))
	}
	if _, err := claudeHostToken(ctx, &surfacetest.FakeCredentials{}, "", false); err == nil {
		t.Fatal("a conversation without an id got a credential")
	}
}

type refusedOnceCredentials struct {
	surfacetest.FakeCredentials
	url string
	mu  sync.Mutex
}

func (r *refusedOnceCredentials) URL() string { return r.url }

func (r *refusedOnceCredentials) Live(string) (string, bool) { return "ahs_live", true }

func (r *refusedOnceCredentials) Pending(context.Context) (string, string, error) {
	return "ahs_pending", "ref-1", nil
}

func (r *refusedOnceCredentials) Claim(string, string) error { return nil }

func (r *refusedOnceCredentials) Unattached(id string, err error) {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.FakeCredentials.Unattached(id, err)
}

// Claude drops an agenthail server that refused it when it opened; the
// conversation keeps running and gets its tools once the server accepts it.
func TestAClaudeConversationWhoseMCPServerRefusedItAtOpenAttachesItLater(t *testing.T) {
	t.Setenv("CLAUDE_CONFIG_DIR", "")
	t.Setenv("FAKE_CLAUDE_MCP_CONNECT", "1")
	previous := claudeMCPRetryWait
	claudeMCPRetryWait = 50 * time.Millisecond
	t.Cleanup(func() { claudeMCPRetryWait = previous })
	var calls atomic.Int32
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if calls.Add(1) == 1 {
			http.Error(w, "refused", http.StatusUnauthorized)
			return
		}
		w.Header().Set("Content-Type", "application/json")
		_, _ = w.Write([]byte(`{"jsonrpc":"2.0","id":0,"result":{}}`))
	}))
	t.Cleanup(server.Close)
	host := claudehosttest.New(t, "")
	host.Start(t)
	c := surfacetest.InDaemon(NewClaude(nil, host.Home))
	credentials := &refusedOnceCredentials{url: server.URL + "/mcp"}
	c.SetMCPCredentials(credentials)
	session, _, err := c.StartSession(context.Background(), surface.SessionStartOptions{Cwd: host.Cwd, Message: "hello"})
	if err != nil {
		t.Fatal(err)
	}
	connects := func() []string {
		data, _ := os.ReadFile(filepath.Join(host.ClaudeDir, "mcp-connects.jsonl"))
		var failures []string
		for _, line := range strings.Split(strings.TrimSpace(string(data)), "\n") {
			var connect struct {
				SessionID string `json:"sessionId"`
				Failure   string `json:"failure"`
			}
			if json.Unmarshal([]byte(line), &connect) == nil && connect.SessionID == session.ID {
				failures = append(failures, connect.Failure)
			}
		}
		return failures
	}
	testkit.Eventually(t, "the agenthail server to attach after its refusal", 10*time.Second, func() bool {
		got := connects()
		return len(got) >= 2 && got[0] == "HTTP 401" && got[len(got)-1] == ""
	})
	credentials.mu.Lock()
	defer credentials.mu.Unlock()
	if len(credentials.UnattachedErrors) != 1 {
		t.Fatalf("unattached reports=%v", credentials.UnattachedErrors)
	}
	if spawns := host.Spawns(t, session.ID); len(spawns) != 1 {
		t.Fatalf("spawns=%d, the conversation was restarted instead of reattached", len(spawns))
	}
}
