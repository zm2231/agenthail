package daemon

import (
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/codexsurface"
)

func TestACodexForkPagesThroughItsParentsHistoryOneExchangeAtATime(t *testing.T) {
	d, r, _, _, _ := daemonFixture(t)
	home := t.TempDir()
	t.Setenv("CODEX_HOME", home)
	fixture := "../../scripts/fixtures/codex-fork"
	if err := os.CopyFS(filepath.Join(home, "sessions"), os.DirFS(filepath.Join(fixture, "sessions"))); err != nil {
		t.Fatal(err)
	}
	var lineage struct {
		Grandchild string `json:"grandchild"`
	}
	data, err := os.ReadFile(filepath.Join(fixture, "lineage.json"))
	if err != nil {
		t.Fatal(err)
	}
	if err := json.Unmarshal(data, &lineage); err != nil {
		t.Fatal(err)
	}
	transcript, err := filepath.Glob(filepath.Join(home, "sessions", "*", "*", "*", "rollout-*-"+lineage.Grandchild+".jsonl"))
	if err != nil || len(transcript) != 1 {
		t.Fatalf("grandchild rollout=%v err=%v", transcript, err)
	}
	session := surface.Session{ID: lineage.Grandchild, Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusIdle, Source: "vscode", Transport: "desktop", Transcript: transcript[0], HasLocal: true}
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
