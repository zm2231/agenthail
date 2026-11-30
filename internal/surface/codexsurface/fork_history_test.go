package codexsurface

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"testing"

	"github.com/zm2231/agenthail/internal/surface"
)

func codexForkFixtureHome(t *testing.T) (CodexHome, codexForkLineage) {
	t.Helper()
	home := CodexHome{Codex: t.TempDir(), State: t.TempDir()}
	if err := os.CopyFS(home.sessionsDir(), os.DirFS(filepath.Join(codexForkFixture, "sessions"))); err != nil {
		t.Fatal(err)
	}
	data, err := os.ReadFile(filepath.Join(codexForkFixture, "lineage.json"))
	if err != nil {
		t.Fatal(err)
	}
	var lineage codexForkLineage
	if err := json.Unmarshal(data, &lineage); err != nil {
		t.Fatal(err)
	}
	return home, lineage
}

func TestACodexForkReadsTheSameHistoryWholeAndOneExchangeAtATime(t *testing.T) {
	home, lineage := codexForkFixtureHome(t)
	for _, check := range []struct {
		thread string
		want   []string
	}{
		{lineage.Parent, []string{"parent one", "ok", "parent four", "ok"}},
		{lineage.Fork, codexForkMessages},
		{lineage.Grandchild, codexGrandchildMessages},
	} {
		current := home.rolloutFile(&surface.Session{ID: check.thread})
		whole, err := readCodexTranscriptPage(context.Background(), home, current, check.thread, 0, 0)
		if err != nil {
			t.Fatal(err)
		}
		if got := messageTexts(whole.Items); !slices.Equal(got, check.want) || whole.Warning != "" {
			t.Fatalf("%s messages=%q warning=%q, want %q", check.thread, got, whole.Warning, check.want)
		}
		if userMessages(whole.Items) != len(whole.Exchanges) {
			t.Fatalf("%s has %d prompts and %d exchanges", check.thread, userMessages(whole.Items), len(whole.Exchanges))
		}
		var paged []string
		for before, pages := int64(0), 0; ; pages++ {
			if pages > len(check.want) {
				t.Fatalf("%s paging did not reach the start: %q", check.thread, paged)
			}
			page, err := readCodexTranscriptPage(context.Background(), home, current, check.thread, before, 1)
			if err != nil {
				t.Fatal(err)
			}
			if page.TranscriptIdentity != whole.TranscriptIdentity {
				t.Fatalf("%s page identity=%q, want the current rollout's %q", check.thread, page.TranscriptIdentity, whole.TranscriptIdentity)
			}
			paged = append(messageTexts(page.Items), paged...)
			if page.NextBefore == 0 {
				break
			}
			before = page.NextBefore
		}
		if !slices.Equal(paged, check.want) {
			t.Fatalf("%s paged messages=%q, want %q", check.thread, paged, check.want)
		}
	}
}

func TestForksThatContinueEachOtherShowOnlyTheirOwnTurns(t *testing.T) {
	home := CodexHome{Codex: t.TempDir(), State: t.TempDir()}
	first, second := "01a2280d-0000-7000-8000-00000000000a", "01a2280d-0000-7000-8000-00000000000b"
	write := func(thread, parent, text string) string {
		ordinal := 0
		meta := fmt.Sprintf(`{"type":"session_meta","payload":{"id":%q,"forked_from_id":%q,"history_base":{"thread_id":%q,"end_byte_offset":0}}}`, thread, parent, parent) + "\n"
		path := filepath.Join(home.sessionsDir(), "2026", "11", "29", "rollout-2026-11-29T16-00-00-"+thread+".jsonl")
		if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, []byte(meta+continuedTurnRecords(thread+"-turn", text, "ok", &ordinal)), 0o600); err != nil {
			t.Fatal(err)
		}
		return path
	}
	current := write(first, second, "first fork")
	write(second, first, "second fork")
	page, err := readCodexTranscriptPage(context.Background(), home, current, first, 0, 0)
	if err != nil {
		t.Fatal(err)
	}
	if got := messageTexts(page.Items); !slices.Equal(got, []string{"first fork", "ok"}) || page.Warning == "" {
		t.Fatalf("messages=%q warning=%q, want the fork's own turn and a warning", got, page.Warning)
	}
}
