package daemon

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/proxyacct/proxyaccttest"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/testkit"
)

// sharedProxy serves one Claude account whose session, week and Fable week
// stand at the given utilizations, each under a 60% ceiling.
func sharedProxy(t *testing.T, session, week, fableWeek float64) *proxyaccttest.Proxy {
	t.Helper()
	proxy := proxyaccttest.New(t)
	now := time.Now().UTC()
	proxy.Files.Store(fmt.Sprintf(`{"files":[{"name":"claude-pool.json","provider":"claude","email":"pool@example.com","status":"active","quota_ceiling":{"5h":60,"7d":60,"7d_oi":60},
 "quota":{"observed_at":%q,"signals":{"Anthropic-Ratelimit-Unified-5h-Utilization":"%.2f","Anthropic-Ratelimit-Unified-5h-Reset":"%d","Anthropic-Ratelimit-Unified-7d-Utilization":"%.2f","Anthropic-Ratelimit-Unified-7d-Reset":"%d","Anthropic-Ratelimit-Unified-7d_oi-Utilization":"%.2f","Anthropic-Ratelimit-Unified-7d_oi-Reset":"%d"}}}]}`,
		now.Format(time.RFC3339), session, now.Add(3*time.Hour).Unix(), week, now.Add(50*time.Hour).Unix(), fableWeek, now.Add(50*time.Hour).Unix()))
	return proxy
}

func proxyEntry(t *testing.T, proxy *proxyaccttest.Proxy) func(string) string {
	return namedProxyEntries(t, map[string]*proxyaccttest.Proxy{"shared": proxy})
}

func namedProxyEntries(t *testing.T, proxies map[string]*proxyaccttest.Proxy) func(string) string {
	return func(home string) string {
		key := proxyaccttest.KeyFile(t, home, proxyaccttest.Key, 0o600)
		var entries []string
		for name, proxy := range proxies {
			entries = append(entries, `{"name":"`+name+`","url":"`+proxy.Server.URL+`","management":{"file":"`+key+`"}}`)
		}
		return strings.Join(entries, ",")
	}
}

// moveStops runs the move half of a pass over the recorded stops; the full
// pass would first read the fake transcripts, which hold no refusal.
func moveStops(d *Daemon, now time.Time) {
	d.moveStoppedSessions(now)
}

func awaitProxyReading(t *testing.T, d *Daemon) {
	t.Helper()
	home, _ := os.UserHomeDir()
	configs, err := surface.ConfiguredProxies(home)
	if err != nil || len(configs) == 0 {
		t.Fatalf("configs=%+v err=%v", configs, err)
	}
	for _, config := range configs {
		testkit.Eventually(t, "the "+config.Name+" proxy's accounts", 10*time.Second, func() bool {
			reading := d.proxyUsage.Cached(config, time.Now())
			return reading != nil && reading.Err == nil
		})
	}
}

func TestAStoppedSessionMovesToAProxyWithRoomOnceRatherThanToAnotherAccount(t *testing.T) {
	proxy := sharedProxy(t, 0.12, 0.30, 0.10)
	node, second, pool := limitMoveNodeWith(t, "10", proxyEntry(t, proxy))
	session := startMovable(t, node)
	primary := filepath.Join(node.host.Home, ".claude")
	stopAtLimit(t, node, session, primary, "u1", time.Now().Add(-time.Minute))
	awaitProxyReading(t, node.daemon)
	readClaudeUsage(t, node.daemon)
	if offer := node.daemon.limitMoveOffer(session.ID, time.Now()); offer == nil || offer.Root != "pool" {
		t.Fatalf("offer=%+v, want the proxy root", offer)
	}

	moveStops(node.daemon, time.Now())
	testkit.Eventually(t, "the move to the proxy root", 30*time.Second, func() bool {
		return transcriptUnder(pool, session.ID) != "" && limitStopState(t, node, session.ID) == registry.LimitResumeReleased
	})
	if transcriptUnder(primary, session.ID) != "" || transcriptUnder(second, session.ID) != "" {
		t.Fatal("the session is left on, or went to, a directly signed-in root")
	}
	spawns := len(node.host.Spawns(t, session.ID))
	moveStops(node.daemon, time.Now().Add(time.Minute))
	if again := len(node.host.Spawns(t, session.ID)); again != spawns {
		t.Fatalf("a released stop was acted on again: %d spawns, then %d", spawns, again)
	}
	if writes := proxy.Writes(); len(writes) != 0 {
		t.Fatalf("the switch wrote to the proxy: %v", writes)
	}
}

func TestAStoppedSessionWaitsWhenTheProxyIsFullEvenIfAnotherAccountHasRoom(t *testing.T) {
	proxy := sharedProxy(t, 0.70, 0.30, 0.10)
	node, second, _ := limitMoveNodeWith(t, "10", proxyEntry(t, proxy))
	session := startMovable(t, node)
	primary := filepath.Join(node.host.Home, ".claude")
	stopAtLimit(t, node, session, primary, "u1", time.Now().Add(-time.Minute))
	awaitProxyReading(t, node.daemon)
	readClaudeUsage(t, node.daemon)

	moveStops(node.daemon, time.Now())
	if claimed, moving := node.daemon.claimLimitMove(session.ID, "u1"); !claimed || moving {
		t.Fatalf("a move started with the proxy full: claimed=%v moving=%v", claimed, moving)
	}
	node.daemon.unclaimLimitMove(session.ID)
	if transcriptUnder(primary, session.ID) == "" || transcriptUnder(second, session.ID) != "" || limitStopState(t, node, session.ID) != registry.LimitResumeWaiting {
		t.Fatal("the session left its root with the proxy full")
	}
	if writes := proxy.Writes(); len(writes) != 0 {
		t.Fatalf("the switch wrote to the proxy: %v", writes)
	}
}

func TestAStopOnAProxyRootIsOfferedTheNextProxyWithRoomBeforeASignedInRoot(t *testing.T) {
	shared, spare := sharedProxy(t, 0.12, 0.30, 0.10), sharedProxy(t, 0.12, 0.30, 0.10)
	node, _, pool := limitMoveNodeWith(t, "10", namedProxyEntries(t, map[string]*proxyaccttest.Proxy{"shared": shared, "spare": spare}), func(home string) string {
		root := filepath.Join(home, ".spare", ".claude")
		writeUsageFixture(t, map[string]string{filepath.Join(root, ".claude.json"): `{}`})
		return `{"path":"` + root + `","proxy":"spare"}`
	})
	session := startMovable(t, node)
	stopAtLimit(t, node, session, pool, "u1", time.Now().Add(-time.Minute))
	awaitProxyReading(t, node.daemon)
	readClaudeUsage(t, node.daemon)
	if offer := node.daemon.limitMoveOffer(session.ID, time.Now()); offer == nil || offer.Root != "spare" {
		t.Fatalf("offer=%+v, want the spare proxy's root, not the stop's own proxy or a signed-in root", offer)
	}
}

func TestAStoppedSessionMovesToAFullProxyOnceItFrees(t *testing.T) {
	proxy := sharedProxy(t, 0.70, 0.30, 0.10)
	frees := time.Now().Add(3 * time.Hour)
	node, second, pool := limitMoveNodeWith(t, "100", proxyEntry(t, proxy))
	session := startMovable(t, node)
	primary := filepath.Join(node.host.Home, ".claude")
	refusedAt := time.Now().Add(-time.Minute).Truncate(time.Second)
	if err := node.reg.RecordLimitStop(*session, primary, surface.LimitStop{TurnID: "u1", RefusedAt: refusedAt, ResetsAt: refusedAt.Add(30 * time.Hour)}); err != nil {
		t.Fatal(err)
	}
	awaitProxyReading(t, node.daemon)

	moveStops(node.daemon, time.Now())
	if row := node.daemon.limitResumeRow(session.ID); row == nil || !row.ResetsAt.Equal(refusedAt.Add(30*time.Hour)) {
		t.Fatalf("row=%+v, want the stop's own reset", row)
	}
	if transcriptUnder(pool, session.ID) != "" {
		t.Fatal("the session moved while the proxy was full")
	}
	moveStops(node.daemon, frees.Add(time.Minute))
	testkit.Eventually(t, "the move once the proxy frees", 30*time.Second, func() bool {
		return transcriptUnder(pool, session.ID) != "" && limitStopState(t, node, session.ID) == registry.LimitResumeReleased
	})
	if transcriptUnder(primary, session.ID) != "" || transcriptUnder(second, session.ID) != "" {
		t.Fatal("the session is left on, or went to, a directly signed-in root")
	}
	if writes := proxy.Writes(); len(writes) != 0 {
		t.Fatalf("the switch wrote to the proxy: %v", writes)
	}
}

// switchFixture is a limit fixture on a host whose roots are the primary,
// signed in directly, and pool, which runs through the shared proxy.
func switchFixture(t *testing.T, proxy *proxyaccttest.Proxy, ids ...string) (*limitFixture, string, string) {
	t.Helper()
	home := t.TempDir()
	t.Setenv("HOME", home)
	t.Setenv("CLAUDE_CONFIG_DIR", "")
	primary := filepath.Join(home, ".claude")
	pool := filepath.Join(home, ".pool", ".claude")
	writeUsageFixture(t, map[string]string{
		filepath.Join(home, ".agenthail", "config.json"): `{"claudeConfigDirs":[{"path":"` + pool + `","proxy":"shared"}],"proxies":[` + proxyEntry(t, proxy)(home) + `]}`,
		filepath.Join(home, ".claude.json"):              `{"oauthAccount":{"accountUuid":"acct-a","emailAddress":"me@example.com","organizationUuid":"org-a"}}`,
		filepath.Join(pool, ".claude.json"):              `{}`,
	})
	f := newLimitFixture(t, ids...)
	awaitProxyReading(t, f.d)
	return f, primary, pool
}

func TestAHostedSessionOnAProxyRootWaitsForTheReset(t *testing.T) {
	proxy := sharedProxy(t, 0.12, 0.30, 0.10)
	f, _, pool := switchFixture(t, proxy, "stopped")
	f.hosted("stopped")
	refusedAt := time.Now().Add(-time.Minute).Truncate(time.Second)
	f.refused("stopped", pool, "u1", refusedAt, refusedAt.Add(30*time.Hour))
	f.pass(refusedAt.Add(time.Second))
	f.pass(refusedAt.Add(time.Minute))
	if state, queued := f.state("stopped"), f.queued("stopped"); state != registry.LimitResumeWaiting || len(queued) != 0 {
		t.Fatalf("state=%q queued=%q, want the stop left waiting with nothing sent", state, queued)
	}
	if writes := proxy.Writes(); len(writes) != 0 {
		t.Fatalf("the pass wrote to the proxy: %v", writes)
	}
}

func TestOnlyAHostedSessionThatIsNoCoordinatorMovesAndOnlyWhileItsResetIsFar(t *testing.T) {
	proxy := sharedProxy(t, 0.12, 0.30, 0.70)
	f, primary, _ := switchFixture(t, proxy, "worker", "terminal", "lead", "fable", "soon")
	for _, id := range []string{"worker", "lead", "fable", "soon"} {
		f.hosted(id)
	}
	fable := f.fake.sessions["fable"]
	fable.ConfiguredModel = "claude-fable-5-2"
	if err := f.r.RecordObservedSession(fable); err != nil {
		t.Fatal(err)
	}
	if err := f.r.SetAlias("widget-lead", "lead"); err != nil {
		t.Fatal(err)
	}
	if _, err := f.r.SetCoordinator(registry.CoordinatorSpec{ProjectID: "widget", Name: "widget-lead", Surface: "claude", ProjectRoot: f.dir, Cwd: f.dir}, registry.CoordinatorChange{SessionID: "lead", ChangedBy: "fixture"}); err != nil {
		t.Fatal(err)
	}
	now := time.Now()
	stop := func(id string, resets time.Duration) registry.LimitResume {
		return registry.LimitResume{SessionID: id, TurnID: "u1", AccountKey: primary, RefusedAt: now.Add(-time.Minute), ResetsAt: now.Add(resets), State: registry.LimitResumeWaiting}
	}
	for _, test := range []struct {
		name string
		stop registry.LimitResume
		want bool
	}{
		{"a hosted session", stop("worker", time.Hour), true},
		{"a terminal session", stop("terminal", time.Hour), false},
		{"a coordinator", stop("lead", time.Hour), false},
		{"a Fable session over the proxy's Fable week", stop("fable", time.Hour), false},
		{"a stop whose reset is close", stop("soon", 10*time.Minute), false},
	} {
		root, ok := f.d.limitMoveTarget(f.d.readProxyView(now), test.stop, now)
		if moved := ok && root.Name == "pool"; moved != test.want || ok && !moved {
			t.Errorf("%s: root=%+v ok=%v, want a move to pool %v and nothing else", test.name, root, ok, test.want)
		}
	}
	if writes := proxy.Writes(); len(writes) != 0 {
		t.Fatalf("the switch wrote to the proxy: %v", writes)
	}
}
