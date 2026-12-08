package daemon

import (
	"encoding/json"
	"io/fs"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"testing"
	"testing/fstest"

	"github.com/zm2231/agenthail/internal/extension"
	"github.com/zm2231/agenthail/internal/gitstore"
	"github.com/zm2231/agenthail/internal/surface"
)

const catalogServer = `
import fs from 'node:fs';
import path from 'node:path';

export default async function (ah: any) {
  const marks = path.join(ah.dir, '..', '..', 'marks');
  fs.appendFileSync(marks, 'VERSION load\n');
  const rows = ah.table('rows');
  ah.db.exec("CREATE TABLE IF NOT EXISTS " + rows + " (version TEXT)");
  ah.job({ name: 'sync', everySeconds: 60, run: () => {
    fs.appendFileSync(marks, 'VERSION job\n');
    ah.db.prepare("INSERT INTO " + rows + " VALUES ('VERSION')").run();
  } });
  ah.action('rows', () => ah.db.prepare("SELECT version FROM " + rows + " ORDER BY rowid").all().map((row: any) => row.version));
}
`

type fakeCatalog map[string]fstest.MapFS

func (c fakeCatalog) IDs() []string {
	return slices.Sorted(func(yield func(string) bool) {
		for id := range c {
			if !yield(id) {
				return
			}
		}
	})
}

func (c fakeCatalog) Folder(id string) (fs.FS, bool) {
	files, ok := c[id]
	return files, ok
}

func syncCatalog(version string, extra map[string]string) fakeCatalog {
	files := fstest.MapFS{
		"extension.json": {Data: []byte(`{"label": "Sync", "capabilities": ["ledger"]}`)},
		"server.ts":      {Data: []byte(strings.ReplaceAll(catalogServer, "VERSION", version))},
	}
	for name, body := range extra {
		files[name] = &fstest.MapFile{Data: []byte(body)}
	}
	return fakeCatalog{"sync": files}
}

type catalogRun struct {
	f       *extensionFixture
	mu      sync.Mutex
	notices []string
}

func startCatalogDaemon(t *testing.T, home string, catalog fakeCatalog) *catalogRun {
	t.Helper()
	run := &catalogRun{}
	run.f = startExtensionDaemon(t, home, extensionDaemonOptions{catalog: catalog, notify: func(_, message, _, _, _ string, _ []surface.RequestAction) error {
		run.mu.Lock()
		defer run.mu.Unlock()
		run.notices = append(run.notices, message)
		return nil
	}})
	t.Cleanup(run.f.d.extensions.mounts.close)
	eventually(t, "the extension host runs", func() bool { return run.f.d.extensionsView().Host == "running" })
	return run
}

func (run *catalogRun) sync(t *testing.T) extensionView {
	t.Helper()
	var found extensionView
	eventually(t, "sync loads", func() bool {
		for _, ext := range run.f.d.extensionsView().Extensions {
			if ext.ID == "sync" {
				found = ext
			}
		}
		return found.State == "loaded"
	})
	return found
}

func marks(t *testing.T, home string) string {
	t.Helper()
	data, err := os.ReadFile(filepath.Join(home, ".agenthail", "marks"))
	if err != nil && !os.IsNotExist(err) {
		t.Fatal(err)
	}
	return string(data)
}

func installSync(t *testing.T, home string) {
	t.Helper()
	if err := os.MkdirAll(extension.Workspace(home), 0o700); err != nil {
		t.Fatal(err)
	}
	run := startCatalogDaemon(t, home, syncCatalog("v1", map[string]string{"lib/old.ts": "export {}\n"}))
	if response, body := run.f.request(t, http.MethodPost, "/api/v1/extensions", "secret", map[string]string{"action": "install", "id": "sync"}); response.StatusCode != http.StatusOK {
		t.Fatalf("install answered %d %s", response.StatusCode, body)
	}
	if response, body := run.f.request(t, http.MethodPost, "/api/v1/extensions", "secret", map[string]string{"action": "approve", "id": "sync"}); response.StatusCode != http.StatusOK {
		t.Fatalf("approve answered %d %s", response.StatusCode, body)
	}
	if _, err := run.f.d.extensions.approvals.SetLedgers("sync", []string{"alpha"}, nil); err != nil {
		t.Fatal(err)
	}
	run.sync(t)
	eventually(t, "the installed version's job runs", func() bool { return strings.Contains(marks(t, home), "v1 job") })
	run.f.stop()
	if err := os.Remove(filepath.Join(home, ".agenthail", "marks")); err != nil {
		t.Fatal(err)
	}
}

func TestAnAgenthailUpdateReplacesAnUntouchedShippedExtensionBeforeItsOldCodeRuns(t *testing.T) {
	home := extensionTestHome(t)
	installSync(t, home)

	run := startCatalogDaemon(t, home, syncCatalog("v2", nil))
	loaded := run.sync(t)
	eventually(t, "the shipped version's job runs", func() bool { return strings.Contains(marks(t, home), "v2 job") })
	if got := marks(t, home); strings.Contains(got, "v1") {
		t.Fatalf("the old copy ran after the update:\n%s", got)
	}
	dir := filepath.Join(extension.Workspace(home), "sync")
	if _, err := os.Stat(filepath.Join(dir, "lib", "old.ts")); !os.IsNotExist(err) {
		t.Fatalf("a file the shipped version dropped is still there: %v", err)
	}
	if !slices.Equal(loaded.Capabilities, []string{extension.LedgerCapability}) || len(loaded.Pending) != 0 || loaded.Differs {
		t.Fatalf("the update lost the approval or reads as differing: %+v", loaded)
	}
	if grant, err := run.f.d.extensions.approvals.Granted("sync"); err != nil || !slices.Equal(grant.Ledgers, []string{"alpha"}) {
		t.Fatalf("the update lost the ledger grant: %+v %v", grant, err)
	}
	var rows []string
	if err := json.Unmarshal(run.f.callExtension(t, "sync", "rows", nil), &rows); err != nil || len(rows) < 2 || rows[0] != "v1" || !slices.Contains(rows, "v2") {
		t.Fatalf("the extension's table after the update holds %v (%v), want the old rows kept", rows, err)
	}

	history, err := run.f.d.extensionHistory()
	if err != nil {
		t.Fatal(err)
	}
	changes, err := history.Log(1, "HEAD", "sync")
	if err != nil || len(changes) != 1 || changes[0].Author != gitstore.Agenthail || changes[0].Message != "Update sync from Agenthail" {
		t.Fatalf("the update is not Agenthail's change in the history: %+v %v", changes, err)
	}
	if response, body := run.f.request(t, http.MethodPost, "/api/v1/extensions/history/"+changes[0].Rev+"/undo", "secret", nil); response.StatusCode != http.StatusOK {
		t.Fatalf("undoing the update answered %d %s", response.StatusCode, body)
	}
	if _, err := os.Stat(filepath.Join(dir, "lib", "old.ts")); err != nil {
		t.Fatalf("undoing the update did not bring the old copy back: %v", err)
	}
	eventually(t, "the undone copy reads as differing", func() bool {
		for _, ext := range run.f.d.extensionsView().Extensions {
			if ext.ID == "sync" {
				return ext.Differs
			}
		}
		return false
	})
}

func TestAnEditedShippedExtensionIsLeftAloneMarkedAndThePersonTold(t *testing.T) {
	home := extensionTestHome(t)
	installSync(t, home)
	server := filepath.Join(extension.Workspace(home), "sync", "server.ts")
	original, err := os.ReadFile(server)
	if err != nil {
		t.Fatal(err)
	}
	edited := append(original, []byte("// mine\n")...)
	if err := os.WriteFile(server, edited, 0o600); err != nil {
		t.Fatal(err)
	}

	run := startCatalogDaemon(t, home, syncCatalog("v2", nil))
	loaded := run.sync(t)
	if got, err := os.ReadFile(server); err != nil || string(got) != string(edited) {
		t.Fatalf("the edited copy was overwritten: %v\n%s", err, got)
	}
	if !loaded.Differs {
		t.Fatalf("the edited copy does not read as differing: %+v", loaded)
	}
	run.mu.Lock()
	notices := slices.Clone(run.notices)
	run.mu.Unlock()
	if len(notices) != 1 || !strings.Contains(notices[0], "agenthail extensions install sync") {
		t.Fatalf("the person was told %q, want one notice naming how to replace it", notices)
	}
	run.f.stop()

	again := startCatalogDaemon(t, home, syncCatalog("v2", nil))
	again.sync(t)
	again.mu.Lock()
	repeated := len(again.notices)
	again.mu.Unlock()
	if repeated != 0 {
		t.Fatalf("a restart on the same version told the person again")
	}
	if response, body := again.f.request(t, http.MethodPost, "/api/v1/extensions", "secret", map[string]string{"action": "install", "id": "sync"}); response.StatusCode != http.StatusOK {
		t.Fatalf("install answered %d %s", response.StatusCode, body)
	}
	for _, ext := range again.f.d.extensionsView().Extensions {
		if ext.ID == "sync" && ext.Differs {
			t.Fatalf("installing the shipped version left the copy marked as differing")
		}
	}
}
