package claudesurface

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"testing"

	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/claudesurface/claudetest"
	"github.com/zm2231/agenthail/internal/surface/surfacetest"
)

func TestATerminalConversationResumedInTheHostKeepsItsTerminalEntrypoint(t *testing.T) {
	t.Setenv("CLAUDE_CONFIG_DIR", "")
	fixture := claudetest.New(t)
	path := fixture.Transcript(fixtureConversation, fixture.Home)
	started := `{"type":"user","uuid":"first","sessionId":"` + fixtureConversation + `","cwd":"` + fixture.Home + `","entrypoint":"cli","message":{"role":"user","content":"look at this"}}` + "\n"
	rest, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, append([]byte(started), rest...), 0o600); err != nil {
		t.Fatal(err)
	}
	fixture.Record(fixtureConversation, fixture.Home, "session_fixture")
	recordPath := filepath.Join(fixture.Root, "sessions", fmt.Sprint(fixture.PID)+".json")
	data, err := os.ReadFile(recordPath)
	if err != nil {
		t.Fatal(err)
	}
	var record map[string]any
	if err := json.Unmarshal(data, &record); err != nil {
		t.Fatal(err)
	}
	record["entrypoint"] = "sdk-ts"
	if data, err = json.Marshal(record); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(recordPath, data, 0o600); err != nil {
		t.Fatal(err)
	}
	c := surfacetest.InDaemon(NewClaude(nil, fixture.Home))
	session, err := c.Resolve(context.Background(), fixtureConversation)
	if err != nil {
		t.Fatal(err)
	}
	if session.Entrypoint != "cli" {
		t.Fatalf("a terminal conversation whose process the host now runs as sdk-ts reads entrypoint %q", session.Entrypoint)
	}
	if session.Surface != surface.KindClaude {
		t.Fatalf("resolved %+v", session)
	}
}
