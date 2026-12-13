package daemon

import (
	"context"
	"net/http"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/claudehost/claudehosttest"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/registry/registrytest"
	"github.com/zm2231/agenthail/internal/signin"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/browsercookie"
	"github.com/zm2231/agenthail/internal/surface/claudesurface"
	"github.com/zm2231/agenthail/internal/surface/claudesurface/claudetest"
)

// limitNodeWith takes the proxy entries of the host's config, given the
// home the node runs in, and any roots it lists after pool.
func limitNodeWith(t *testing.T, workPercent string, proxy func(home string) string, extraRoots ...func(home string) string) (*moveNode, string, string) {
	t.Helper()
	t.Setenv("HOME", t.TempDir())
	t.Setenv("CLAUDE_CONFIG_DIR", "")
	claudetest.New(t)
	allowLoopbackHosts(t)
	host := claudehosttest.New(t, "")
	host.Start(t)
	t.Setenv("HOME", host.Home)
	second := filepath.Join(host.Home, ".work", ".claude")
	pool := filepath.Join(host.Home, ".pool", ".claude")
	writeUsageFixture(t, map[string]string{
		filepath.Join(host.Home, ".agenthail", "config.json"): `{"claudeConfigDirs":["` + second + `",{"path":"` + pool + `","proxy":"shared"}` + extraRootEntries(host.Home, extraRoots) + `],"proxies":[` + proxy(host.Home) + `]}`,
		filepath.Join(host.Home, ".claude.json"):              `{"oauthAccount":{"accountUuid":"acct-a","emailAddress":"me@example.com","organizationUuid":"org-a"}}`,
		filepath.Join(second, ".claude.json"):                 `{"oauthAccount":{"accountUuid":"acct-b","emailAddress":"work@example.com","organizationUuid":"org-b"}}`,
		filepath.Join(pool, ".claude.json"):                   `{}`,
	})
	resets := time.Now().Add(3 * time.Hour).UTC().Format(time.RFC3339)
	percent := map[string]string{"org-a": "100", "org-b": workPercent}
	profiles := []signin.Source{{ProfileID: "sp_a", Label: "a", Browser: signin.Chrome, Dir: "/a"}, {ProfileID: "sp_b", Label: "b", Browser: signin.Chrome, Dir: "/b"}}
	claude := claudesurface.NewClaudeWithRequest(candidates(profiles), host.Home, func(_ context.Context, _ string, url string, _ map[string]string, _ string, cookies browsercookie.Source, _ time.Duration) (int, string, error) {
		if strings.HasSuffix(url, "/api/account") {
			return 200, `{"uuid":"acct` + strings.ReplaceAll(cookies.Signin.Dir, "/", "-") + `"}`, nil
		}
		for org, value := range percent {
			if strings.HasSuffix(url, "/api/organizations/"+org+"/usage") {
				return 200, `{"limits":[{"kind":"session","percent":` + value + `,"resets_at":"` + resets + `"}]}`, nil
			}
		}
		return 404, "{}", nil
	})
	reg, err := registry.Open(registrytest.Path(t))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = reg.Close() })
	d := newTestDaemon(t, reg, []surface.Surface{claude})
	node := &federationNode{daemon: d, reg: reg, gate: &actionGate{}}
	node.handler = d.dashboardHandler(&dashboardServer{token: dashboardTestToken})
	return &moveNode{federationNode: node, host: host, claude: claude}, second, pool
}

func extraRootEntries(home string, roots []func(string) string) string {
	var entries string
	for _, root := range roots {
		entries += "," + root(home)
	}
	return entries
}

func stopAtLimit(t *testing.T, node *moveNode, session *surface.Session, account, turn string, refusedAt time.Time) {
	t.Helper()
	if err := node.reg.RecordLimitStop(*session, account, surface.LimitStop{TurnID: turn, RefusedAt: refusedAt, ResetsAt: refusedAt.Add(3 * time.Hour)}); err != nil {
		t.Fatal(err)
	}
	node.daemon.limitStops.offers.forget()
}

func limitStopState(t *testing.T, node *moveNode, sessionID string) registry.LimitResumeState {
	t.Helper()
	stop, found, err := node.reg.LimitResumeFor(sessionID)
	if err != nil || !found {
		t.Fatalf("stop found=%v err=%v", found, err)
	}
	return stop.State
}

func TestASessionThatIsSwitchingCannotBeSwitchedAgain(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	f := newLimitFixture(t, "worker")
	refusedAt := time.Now().Add(-time.Minute).Truncate(time.Second)
	f.refused("worker", "/roots/work", "u1", refusedAt, refusedAt.Add(time.Hour))
	f.pass(refusedAt.Add(time.Second))
	handler := dashboardRouter(f.d)
	if claimed, _ := f.d.claimLimitSwitch("worker", "u0"); claimed {
		t.Fatal("a move claimed a turn the stop is not on")
	}
	if claimed, _ := f.d.claimLimitSwitch("worker", "u1"); !claimed {
		t.Fatal("a waiting stop was not claimed for its move")
	}
	if _, moving := f.d.claimLimitSwitch("worker", ""); !moving {
		t.Fatal("a second move claimed a session already moving")
	}
	if response := serveDashboardRequest(handler, http.MethodPost, "/api/v1/actions", `{"action":"limit-switch","sessionId":"worker","account":"claude-team.json"}`); response.Code != http.StatusConflict || !strings.Contains(response.Body.String(), "switch_busy") {
		t.Fatalf("limit-switch during a switch: status=%d body=%s", response.Code, response.Body.String())
	}
	if state := f.state("worker"); state != registry.LimitResumeWaiting {
		t.Fatalf("a stop changed while its session moved: %s", state)
	}
	f.d.unclaimLimitSwitch("worker")
	if claimed, _ := f.d.claimLimitSwitch("worker", ""); !claimed {
		t.Fatal("a waiting stop could not be claimed once the earlier move let go")
	}
}
