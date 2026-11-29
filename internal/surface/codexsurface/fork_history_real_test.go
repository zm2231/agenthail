package codexsurface

import (
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"testing"

	"github.com/tidwall/gjson"
	"github.com/zm2231/agenthail/internal/surface"
)

const codexForkFixture = "../../../scripts/fixtures/codex-fork"

// codexForkLineage names the threads of the fork fixture: the parent was
// rewound before a fork took it, and the fork was rewound before it was
// forked again.
type codexForkLineage struct {
	Parent     string `json:"parent"`
	Fork       string `json:"fork"`
	Grandchild string `json:"grandchild"`
}

var (
	codexForkMessages       = []string{"parent one", "ok", "parent four", "ok", "fork one", "ok"}
	codexGrandchildMessages = append(slices.Clone(codexForkMessages), "grandchild one", "ok")
)

func codexThreadTurns(t *testing.T, client codexClient, threadID string) []gjson.Result {
	t.Helper()
	response, err := client.Request(context.Background(), "thread/read", map[string]any{"threadId": threadID, "includeTurns": true}, codexAppServerWait)
	if err != nil {
		t.Fatal(err)
	}
	return gjson.Get(codexJSON(response), "result.thread.turns").Array()
}

func revertCodexThread(t *testing.T, client codexClient, threadID, beforeTurnID string) {
	t.Helper()
	if _, err := client.Request(context.Background(), "thread/revert", map[string]any{"threadId": threadID, "beforeTurnId": beforeTurnID}, codexAppServerWait); err != nil {
		t.Fatal(err)
	}
}

func userMessages(items []surface.TimelineItem) int {
	count := 0
	for _, item := range items {
		if item.Kind == "message" && item.Role == "user" {
			count++
		}
	}
	return count
}

// AGENTHAIL_WRITE_FIXTURES=1 writes this run's rollouts as the fork fixture.
func TestARealCodexForkReadsItsParentsHistoryUpToTheForkPoint(t *testing.T) {
	realManagedCodex(t)
	ctx := context.Background()
	codex := isolatedManagedRuntime(t)
	codex.SetCodexConfigStore(newMemoryCodexConfig())
	client, err := dialManagedCodex(ctx)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { client.Close() })
	started, err := client.Request(ctx, "thread/start", map[string]any{"cwd": t.TempDir()}, codexAppServerWait)
	if err != nil {
		t.Fatal(err)
	}
	parent := &surface.Session{ID: gjson.Get(codexJSON(started), "result.thread.id").String(), Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexAppServer, Source: "agenthail", Transport: codexTransportManaged, Status: surface.StatusIdle}
	realTurn(t, client, parent.ID, "parent one")
	realTurn(t, client, parent.ID, "parent two")
	realTurn(t, client, parent.ID, "parent three")
	revertCodexThread(t, client, parent.ID, codexThreadTurns(t, client, parent.ID)[1].Get("id").String())
	realTurn(t, client, parent.ID, "parent four")

	fork, err := codex.ForkSession(ctx, parent, surface.ForkOptions{})
	if err != nil {
		t.Fatal(err)
	}
	if fork.ForkedFrom != parent.ID {
		t.Fatalf("fork forked from %q, want %q", fork.ForkedFrom, parent.ID)
	}
	realTurn(t, client, fork.ID, "fork one")
	realTurn(t, client, fork.ID, "fork two")
	turns := codexThreadTurns(t, client, fork.ID)
	revertCodexThread(t, client, fork.ID, turns[len(turns)-1].Get("id").String())
	grandchild, err := codex.ForkSession(ctx, fork, surface.ForkOptions{})
	if err != nil {
		t.Fatal(err)
	}
	realTurn(t, client, grandchild.ID, "grandchild one")

	for _, check := range []struct {
		session *surface.Session
		want    []string
	}{{fork, codexForkMessages}, {grandchild, codexGrandchildMessages}} {
		read, err := codex.ReadSession(ctx, check.session, surface.SessionReadRequest{Limit: 50})
		if err != nil {
			t.Fatal(err)
		}
		if got := messageTexts(read.Items); !slices.Equal(got, check.want) {
			t.Fatalf("%s messages=%q, want %q", check.session.ID, got, check.want)
		}
		if native := len(codexThreadTurns(t, client, check.session.ID)); userMessages(read.Items) != native || len(read.Exchanges) != native {
			t.Fatalf("%s shows %d prompts and %d exchanges, Codex holds %d turns", check.session.ID, userMessages(read.Items), len(read.Exchanges), native)
		}
	}

	if os.Getenv("AGENTHAIL_WRITE_FIXTURES") == "" {
		return
	}
	sessions := filepath.Join(os.Getenv("CODEX_HOME"), "sessions")
	if err := os.RemoveAll(codexForkFixture); err != nil {
		t.Fatal(err)
	}
	if err := os.CopyFS(filepath.Join(codexForkFixture, "sessions"), os.DirFS(sessions)); err != nil {
		t.Fatal(err)
	}
	lineage, err := json.MarshalIndent(codexForkLineage{Parent: parent.ID, Fork: fork.ID, Grandchild: grandchild.ID}, "", "  ")
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(codexForkFixture, "lineage.json"), append(lineage, '\n'), 0o644); err != nil {
		t.Fatal(err)
	}
}
