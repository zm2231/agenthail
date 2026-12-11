package cli

import (
	"encoding/json"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func TestLedgerProjectFlagTakesAProjectsIDOrNameAndRefusesOneNoLedgerAnswersTo(t *testing.T) {
	app, reg := cliFixture(t, &cliSurface{kind: surface.KindClaude})
	if _, err := reg.AddProject(registry.ProjectRecord{ID: "p-trackable", WorkspaceRoot: t.TempDir(), Title: "Trackable-Med"}, ""); err != nil {
		t.Fatal(err)
	}
	t.Chdir(t.TempDir())
	key := registry.LedgerProjectKey("p-trackable")
	store := ledger.NewStore(reg.WriteDB(), reg.ReadDB())
	if _, err := store.Work(ledger.WorkRequest{ProjectKey: key, SessionID: "s1", Action: ledger.WorkAdd, Text: "chart the doses"}, time.Now()); err != nil {
		t.Fatal(err)
	}

	for _, named := range []string{key, "p-trackable", "Trackable-Med"} {
		out, err := captureStdout(t, func() error { return app.runLedger([]string{"work", "list", "--project", named, "--json"}) })
		if err != nil {
			t.Fatalf("--project %s: %v", named, err)
		}
		var items []ledger.WorkItem
		if err := json.Unmarshal([]byte(out), &items); err != nil || len(items) != 1 || items[0].Text != "chart the doses" {
			t.Fatalf("--project %s listed %q (%v)", named, out, err)
		}
	}

	if _, err := reg.AddProject(registry.ProjectRecord{ID: "p-widget", WorkspaceRoot: t.TempDir(), Title: "Widget", Key: "repo:github.com/acme/widget"}, ""); err != nil {
		t.Fatal(err)
	}
	if _, err := store.Work(ledger.WorkRequest{ProjectKey: "repo:github.com/acme/widget", SessionID: "s1", Action: ledger.WorkAdd, Text: "ship the widget"}, time.Now()); err != nil {
		t.Fatal(err)
	}
	if out, err := captureStdout(t, func() error { return app.runLedger([]string{"work", "list", "--project", "p-widget"}) }); err != nil || !strings.Contains(out, "ship the widget") {
		t.Fatalf("--project p-widget printed %q, err=%v; want its repository's ledger", out, err)
	}

	for _, named := range []string{"p-nowhere", "Nowhere-Med", "project:p-nowhere", "repo:github.com/acme/nowhere", "project:p-widget"} {
		for _, args := range [][]string{
			{"work", "list", "--project", named},
			{"digest", "--project", named},
			{"owner", "--project", named},
		} {
			out, err := captureStdout(t, func() error { return app.runLedger(args) })
			if err == nil || !strings.Contains(err.Error(), `named "`+named+`"`) || !strings.Contains(err.Error(), "project:<project id>") {
				t.Fatalf("ledger %v printed %q, err=%v; want a refusal naming the key forms", args, out, err)
			}
		}
	}
}
