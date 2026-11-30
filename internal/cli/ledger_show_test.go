package cli

import (
	"encoding/json"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func TestShowFindsAnAskInTheRequestedProject(t *testing.T) {
	app, store := cliFixture(t, &cliSurface{kind: surface.KindClaude})
	dir := t.TempDir()
	const here, other = "repo:github.com/acme/widget", "repo:github.com/acme/infra"
	if _, err := store.AddProject(registry.ProjectRecord{ID: "proj", WorkspaceRoot: dir, Title: "proj", Key: here}, ""); err != nil {
		t.Fatal(err)
	}
	t.Chdir(dir)
	ls := ledger.NewStore(store.WriteDB(), store.ReadDB())
	u := ledger.Utterance{ProjectKey: other, Ref: "claude-prompt:1", SpeakerID: "person", TargetID: "s1", Text: "rotate the keys", At: time.Now(), CapturedBy: ledger.CapturedByHook}
	if _, _, err := ls.RecordUtterance(u); err != nil {
		t.Fatal(err)
	}
	g, _, err := ls.EnsureGoal(other, "Keys", "s1")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := ls.Attach(ledger.AttachRequest{ProjectKey: other, SessionID: "s1", UtteranceID: u.Ref, As: ledger.AsNewAsk, To: g.ID, Clauses: []string{"rotate the keys"}}); err != nil {
		t.Fatal(err)
	}
	board, err := ls.Board(other)
	if err != nil {
		t.Fatal(err)
	}
	asks := board.AllAsks()
	if len(asks) != 1 {
		t.Fatalf("asks in %s = %+v", other, asks)
	}
	out, err := captureStdout(t, func() error { return app.cmdLedger([]string{"show", asks[0].ID, "--project", other, "--json"}) })
	if err != nil {
		t.Fatal(err)
	}
	var shown ledger.Ask
	if err := json.Unmarshal([]byte(out), &shown); err != nil {
		t.Fatalf("%q: %v", out, err)
	}
	if shown.ID != asks[0].ID || len(shown.Clauses) != 1 || shown.Clauses[0].Text != "rotate the keys" {
		t.Fatalf("show printed %+v", shown)
	}
}
