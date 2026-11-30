package daemon

import (
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/registry/registrytest"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/codexsurface"
)

type codexForkFixture struct {
	Parent     string `json:"parent"`
	Fork       string `json:"fork"`
	Grandchild string `json:"grandchild"`
	home       string
}

func copyCodexForkFixture(t *testing.T) codexForkFixture {
	t.Helper()
	home := t.TempDir()
	t.Setenv("CODEX_HOME", home)
	source := "../../scripts/fixtures/codex-fork"
	if err := os.CopyFS(filepath.Join(home, "sessions"), os.DirFS(filepath.Join(source, "sessions"))); err != nil {
		t.Fatal(err)
	}
	data, err := os.ReadFile(filepath.Join(source, "lineage.json"))
	if err != nil {
		t.Fatal(err)
	}
	fixture := codexForkFixture{home: home}
	if err := json.Unmarshal(data, &fixture); err != nil {
		t.Fatal(err)
	}
	return fixture
}

func (f codexForkFixture) rollout(t *testing.T, name string) string {
	t.Helper()
	paths, err := filepath.Glob(filepath.Join(f.home, "sessions", "*", "*", "*", "rollout-*-"+name+".jsonl"))
	if err != nil || len(paths) != 1 {
		t.Fatalf("rollouts named %s: %v err=%v", name, paths, err)
	}
	return paths[0]
}

func TestACodexForkPagesThroughItsParentsHistoryOneExchangeAtATime(t *testing.T) {
	d, r, _, _, _ := daemonFixture(t)
	fixture := copyCodexForkFixture(t)
	session := surface.Session{ID: fixture.Grandchild, Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusIdle, Source: "vscode", Transport: "desktop", Transcript: fixture.rollout(t, fixture.Grandchild), HasLocal: true}
	if err := r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	adapter := codexsurface.NewCodex("http://127.0.0.1:1")

	want := [][2]string{{"parent one", "ok"}, {"parent four", "ok"}, {"fork one", "ok"}, {"grandchild one", "ok"}}
	var paged [][2]string
	for before, pages := int64(0), 0; ; pages++ {
		if pages > len(want) {
			t.Fatalf("paging did not reach the start after %d pages: %q", pages, paged)
		}
		page, _, err := d.readSessionPage(context.Background(), &session, adapter, before, 1, 5*time.Second, true)
		if err != nil {
			t.Fatal(err)
		}
		var exchanges [][2]string
		for _, exchange := range page.Exchanges {
			exchanges = append(exchanges, [2]string{exchange.User, exchange.Assistant})
		}
		paged = append(exchanges, paged...)
		if page.NextBefore == 0 {
			break
		}
		before = page.NextBefore
	}
	if !slices.Equal(paged, want) {
		t.Fatalf("paged exchanges=%q, want %q", paged, want)
	}
	if messages, sourceErrors := visibleJournalMessages(t, r, session.ID); len(sourceErrors) != 0 || len(messages) != 2*len(want) {
		t.Fatalf("journal messages=%q source errors=%q, want the %d exchanges", messages, sourceErrors, len(want))
	}
}

func TestARewoundCodexForkKeepsItsParentsHistoryAfterARestart(t *testing.T) {
	fixture := copyCodexForkFixture(t)
	reg, err := registry.Open(registrytest.Path(t))
	if err != nil {
		t.Fatal(err)
	}
	defer reg.Close()
	session := surface.Session{ID: fixture.Fork, Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusIdle, Source: "vscode", Transport: "desktop", Transcript: fixture.rollout(t, fixture.Fork), HasLocal: true}
	if err := reg.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	adapter := codexsurface.NewCodex("http://127.0.0.1:1")
	manager := newTestSourceManager(t, reg)
	first, err := manager.prepareStream(context.Background(), &session, adapter)
	if err != nil {
		t.Fatal(err)
	}
	if messages, _ := visibleJournalMessages(t, reg, session.ID); !slices.Equal(messages, []string{"parent one", "ok", "parent four", "ok", "fork one", "ok", "fork two", "ok"}) {
		t.Fatalf("seeded messages=%q", messages)
	}
	first.Cancel()
	waitForSessionSourceGone(t, manager)

	session.Transcript = fixture.rollout(t, fixture.Fork+"_*")
	if err := reg.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	second, err := manager.prepareStream(context.Background(), &session, adapter)
	if err != nil {
		t.Fatalf("the rewound fork's rollout was rejected: %v", err)
	}
	defer second.Cancel()
	messages, sourceErrors := visibleJournalMessages(t, reg, session.ID)
	if want := []string{"parent one", "ok", "parent four", "ok", "fork one", "ok"}; !slices.Equal(messages, want) || len(sourceErrors) != 0 {
		t.Fatalf("messages=%q source errors=%q, want %q", messages, sourceErrors, want)
	}
}
