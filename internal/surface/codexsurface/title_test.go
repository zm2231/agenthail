package codexsurface

import (
	"context"
	"testing"

	"github.com/zm2231/agenthail/internal/codextest"
	"github.com/zm2231/agenthail/internal/surface"
)

func TestCodexTitleIsTheFirstPromptsWordsWithoutItsSender(t *testing.T) {
	daemon := startManagedCodex(t, nil)
	cli, peer := "019f004a-0000-7000-8000-0000000000f1", "019f004a-0000-7000-8000-0000000000f2"
	daemon.AddThread(codextest.Thread{ID: cli, Cwd: t.TempDir(), Turns: []codextest.Turn{{ID: "turn-1", Status: "completed", User: surface.CLILabel + "second ask"}}})
	daemon.AddThread(codextest.Thread{ID: peer, Cwd: t.TempDir(), Turns: []codextest.Turn{{ID: "turn-1", Status: "completed", User: "[from @lead via #ops] ship the fix\nthen report"}}})
	sessions, err := isolatedManagedRuntime(t).List(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	names := map[string]string{}
	for _, session := range sessions {
		names[session.ID] = session.Name
	}
	if names[cli] != "second ask" || names[peer] != "ship the fix" {
		t.Fatalf("names = %v", names)
	}
}
