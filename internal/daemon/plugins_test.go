package daemon

import (
	"os"
	"path/filepath"
	"testing"

	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/registry"
)

// A project's own plugin adds a step to its ledger once the person allows it,
// and whoever reads the work hears of it.
func TestAProjectsPluginAddsAStepToItsLedger(t *testing.T) {
	f := startExtensionDaemon(t, extensionTestHome(t), extensionDaemonOptions{})
	d := f.d
	root := t.TempDir()
	if _, err := d.Registry.AddProject(registry.ProjectRecord{ID: "p-one", WorkspaceRoot: root, Title: "One", Added: true}, ""); err != nil {
		t.Fatal(err)
	}
	key := registry.LedgerProjectKey("p-one")
	dir := filepath.Join(root, ".agenthail", "plugins", "qa")
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	for name, text := range map[string]string{
		"plugin.json": `{"name": "acme.qa", "title": "QA"}`,
		"server.ts": `import { LedgerSteps, plugin } from "@agenthail/api";
export default plugin("acme.qa").server((ah) => ah.change(LedgerSteps, (steps) => steps.toSpliced(4, 0, { id: "qa", label: "QA", phase: "verify", tag: "qa" })));`,
	} {
		if err := os.WriteFile(filepath.Join(dir, name), []byte(text), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	version, err := d.ledgerStore().WorkVersion(key, "")
	if err != nil {
		t.Fatal(err)
	}
	eventually(t, "the plugin is found", func() bool {
		var view struct {
			Plugins []struct{ Name, Home string } `json:"plugins"`
		}
		return d.extensions.host.Client().Call(t.Context(), "plugins", nil, &view) == nil && len(view.Plugins) == 1 && view.Plugins[0].Home == "project:"+key
	})
	if steps := d.ledgerStore().PluginSteps(key); steps != nil {
		t.Fatalf("a plugin nobody allowed changed the steps: %v", steps)
	}
	if err := d.extensions.host.Client().Call(t.Context(), "pluginAllow", map[string]any{"plugin": "acme.qa", "home": "project:" + key, "on": true}, nil); err != nil {
		t.Fatal(err)
	}
	eventually(t, "the step is there", func() bool { return len(d.ledgerStore().PluginSteps(key)) == 7 })
	read, err := d.ledgerStore().Read(key, ledger.ReadRequest{View: "work"})
	if err != nil {
		t.Fatal(err)
	}
	if steps, _ := read["steps"].([]ledger.Step); len(steps) != 7 || steps[4].Label != "QA" {
		t.Fatalf("steps read as %v", read["steps"])
	}
	if now, err := d.ledgerStore().WorkVersion(key, ""); err != nil || now == version {
		t.Fatalf("the ledger's version stayed %q (%v)", now, err)
	}
}
