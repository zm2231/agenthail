package daemon

import (
	"encoding/json"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/zm2231/agenthail/internal/extension"
	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/registry"
)

const ledgerFixtureServer = `
export default function (ah: any) {
  const call = async (tool: string, args: any) => {
    try { return { result: await ah.call(tool, args) }; }
    catch (error: any) { return { code: error.code, message: error.message }; }
  };
  ah.action('read', (input: any) => call('agenthail_ledger_read', input));
  ah.action('write', (input: any) => call('agenthail_ledger_write', input));
}
`

type extensionLedgerAnswer struct {
	Result  json.RawMessage `json:"result"`
	Code    string          `json:"code"`
	Message string          `json:"message"`
}

func (f *extensionFixture) ledgerCall(t *testing.T, action string, input map[string]any) extensionLedgerAnswer {
	t.Helper()
	status, body := f.action(t, action, input)
	var answer extensionLedgerAnswer
	if status != http.StatusOK || json.Unmarshal(body["result"], &answer) != nil {
		t.Fatalf("%s answered %d %s", action, status, body)
	}
	return answer
}

func TestAnExtensionWorksOnlyInTheLedgersThePersonGrantsAndOnlyAsAnOutsideRecorder(t *testing.T) {
	f := startExtensionFixtureWith(t, map[string]string{
		"extension.json": `{"label": "Tracker", "capabilities": ["ledger"]}`,
		"server.ts":      ledgerFixtureServer,
	})
	alpha := addLedgerProject(t, f.d.Registry, "alpha", "repo:github.com/acme/alpha")
	beta := addLedgerProject(t, f.d.Registry, "beta", "repo:github.com/acme/beta")
	worker := alpha.session(t, f.d.Registry, "worker")

	if answer := f.ledgerCall(t, "read", map[string]any{"project": "alpha"}); answer.Code != "capability_missing" {
		t.Fatalf("a read before approval = %+v", answer)
	}
	if response, body := f.request(t, http.MethodPost, "/api/v1/extensions", "secret", map[string]any{"action": "ledgers", "id": "fixture", "add": []string{"alpha"}}); response.StatusCode == http.StatusOK {
		t.Fatalf("granting a ledger before the capability is approved answered %d %s", response.StatusCode, body)
	}
	if response, body := f.request(t, http.MethodPost, "/api/v1/extensions", "secret", map[string]string{"action": "approve", "id": "fixture"}); response.StatusCode != http.StatusOK {
		t.Fatalf("approve answered %d %s", response.StatusCode, body)
	}
	if answer := f.ledgerCall(t, "read", map[string]any{"project": "alpha"}); answer.Code != "capability_missing" || !strings.Contains(answer.Message, "agenthail extensions ledgers fixture +") {
		t.Fatalf("a read of a project not granted = %+v", answer)
	}
	if answer := f.ledgerCall(t, "read", map[string]any{}); answer.Code != "invalid" {
		t.Fatalf("a read naming no project = %+v", answer)
	}

	response, body := f.request(t, http.MethodPost, "/api/v1/extensions", "secret", map[string]any{"action": "ledgers", "id": "fixture", "add": []string{"alpha"}, "sessionId": worker.ID})
	if response.StatusCode != http.StatusForbidden || !strings.Contains(string(body), "ask_the_person") {
		t.Fatalf("a session granting a ledger answered %d %s", response.StatusCode, body)
	}
	asks, err := f.d.Registry.OpenAsks()
	if err != nil || len(asks) != 1 || asks[0].Origin != registry.AskOriginExtensionGrant || !strings.Contains(asks[0].Questions[0].Question, "alpha") {
		t.Fatalf("the person was not asked about alpha: %+v %v", asks, err)
	}
	if response, body := f.request(t, http.MethodPost, "/api/v1/extensions", "secret", map[string]any{"action": "ledgers", "id": "fixture", "add": []string{"alpha"}}); response.StatusCode != http.StatusOK || !strings.Contains(string(body), alpha.key) {
		t.Fatalf("the person granting alpha answered %d %s", response.StatusCode, body)
	}
	if ask, _, _ := f.d.Registry.Ask(asks[0].ID); ask.State == registry.AskOpen {
		t.Fatalf("the ask stayed open after the person granted the same thing: %+v", ask)
	}

	if answer := f.ledgerCall(t, "read", map[string]any{"project": "alpha"}); answer.Code != "" {
		t.Fatalf("a read of a granted project = %+v", answer)
	}
	workSince := func(version string) (ids []string, now string, partial bool) {
		t.Helper()
		var read struct {
			Work    []ledger.WorkItem `json:"work"`
			Version string            `json:"version"`
			Partial bool              `json:"partial"`
		}
		answer := f.ledgerCall(t, "read", map[string]any{"project": "alpha", "view": "work", "since": version})
		if answer.Code != "" || json.Unmarshal(answer.Result, &read) != nil {
			t.Fatalf("reading the work since %q = %+v", version, answer)
		}
		for _, item := range read.Work {
			ids = append(ids, item.ID)
		}
		return ids, read.Version, read.Partial
	}
	_, empty, _ := workSince("")
	added := f.ledgerCall(t, "write", map[string]any{"project": "alpha", "op": "work", "request": map[string]any{"action": "add", "text": "imported from the tracker", "fields": map[string]any{"type": "task", "priority": "P2", "labels": []string{"tracker"}}}})
	var result ledger.WorkResult
	if added.Code != "" || json.Unmarshal(added.Result, &result) != nil || result.Item.ID == "" {
		t.Fatalf("an add in a granted project = %+v", added)
	}
	item := result.Item.ID
	changed, version, partial := workSince(empty)
	if !partial || len(changed) != 1 || changed[0] != item {
		t.Fatalf("the work since before the add = %v partial=%v; want only %s", changed, partial, item)
	}
	if changed, _, partial := workSince(version); !partial || len(changed) != 0 {
		t.Fatalf("the work since the last read = %v partial=%v; want none", changed, partial)
	}
	board, err := f.d.ledgerStore().Board(alpha.key)
	if err != nil {
		t.Fatal(err)
	}
	if got, ok := board.WorkItem(item); !ok || got.CreatedBy != "extension:fixture" {
		t.Fatalf("the item is not recorded as the extension's: %+v", got)
	}
	if answer := f.ledgerCall(t, "write", map[string]any{"project": "beta", "op": "work", "request": map[string]any{"action": "add", "text": "elsewhere"}}); answer.Code != "capability_missing" || workCount(t, f.d, beta.key) != 0 {
		t.Fatalf("a write to a project not granted = %+v", answer)
	}

	write := func(request map[string]any) extensionLedgerAnswer {
		t.Helper()
		request["itemId"] = item
		return f.ledgerCall(t, "write", map[string]any{"project": "alpha", "op": "work", "request": request})
	}
	for _, refused := range []map[string]any{
		{"action": "claim"},
		{"action": "submit"},
		{"action": "approve"},
		{"action": "takeover", "takeover": map[string]any{"then": "release"}},
		{"action": "edit", "change": map[string]any{"priority": "P0"}},
		{"action": "log", "text": "a running log"},
		{"action": "comment", "text": "as the lead", "asLead": true},
	} {
		if answer := write(refused); answer.Code != "capability_missing" {
			t.Fatalf("%v answered %+v, want it refused", refused, answer)
		}
	}
	for _, allowed := range []map[string]any{
		{"action": "comment", "text": "a comment from the tracker"},
		{"action": "edit", "change": map[string]any{"text": "renamed in the tracker", "addLabels": []string{"tracker:ABC-1"}}},
		{"action": "block", "reason": "waiting in the tracker"},
		{"action": "unblock"},
		{"action": "close", "reason": "wontfix: dropped in the tracker"},
		{"action": "reopen"},
	} {
		if answer := write(allowed); answer.Code != "" {
			t.Fatalf("%v answered %+v", allowed, answer)
		}
	}

	if response, body := f.request(t, http.MethodPost, "/api/v1/extensions", "secret", map[string]string{"action": "approve", "id": "fixture"}); response.StatusCode != http.StatusOK || !strings.Contains(string(body), alpha.key) {
		t.Fatalf("approving again dropped the granted ledgers: %d %s", response.StatusCode, body)
	}
	if response, body := f.request(t, http.MethodPost, "/api/v1/extensions", "secret", map[string]any{"action": "ledgers", "id": "fixture", "remove": []string{"alpha"}}); response.StatusCode != http.StatusOK {
		t.Fatalf("removing alpha answered %d %s", response.StatusCode, body)
	}
	if answer := f.ledgerCall(t, "read", map[string]any{"project": "alpha"}); answer.Code != "capability_missing" {
		t.Fatalf("a read after the person removed alpha = %+v", answer)
	}
}

const ledgerListenerServer = `
export default function (ah: any) {
  const seen = ah.table('seen');
  ah.db.exec("CREATE TABLE IF NOT EXISTS " + seen + " (type TEXT, project TEXT)");
  ah.on('*', (event: any) => {
    ah.db.prepare("INSERT INTO " + seen + " VALUES (?, ?)").run(event.type, event.data?.projectKey ?? '');
  });
  ah.action('seen', () => ah.db.prepare("SELECT type, project FROM " + seen + " WHERE type = 'ledger.changed' ORDER BY rowid").all());
  ah.action('add', async (input: any) => ah.call('agenthail_ledger_write', { project: input.project, op: 'work', request: { action: 'add', text: input.text } }));
}
`

func (f *extensionFixture) callExtension(t *testing.T, id, action string, input any) json.RawMessage {
	t.Helper()
	response, body := f.request(t, http.MethodPost, "/api/v1/extensions/"+id+"/call", "secret", map[string]any{"action": action, "input": input})
	var answer struct {
		Result json.RawMessage `json:"result"`
	}
	if response.StatusCode != http.StatusOK || json.Unmarshal(body, &answer) != nil {
		t.Fatalf("%s %s answered %d %s", id, action, response.StatusCode, body)
	}
	return answer.Result
}

func TestOnlyTheExtensionsGrantedAProjectHearItsLedgerChange(t *testing.T) {
	home := extensionTestHome(t)
	workspace := extension.Workspace(home)
	for id, manifest := range map[string]string{
		"granted":   `{"label": "Granted", "capabilities": ["ledger"]}`,
		"ungranted": `{"label": "Ungranted", "capabilities": ["ledger", "read.all"]}`,
	} {
		writeExtension(t, workspace, id, manifest)
		if err := os.WriteFile(filepath.Join(workspace, id, "server.ts"), []byte(ledgerListenerServer), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	f := startExtensionDaemon(t, home, extensionDaemonOptions{})
	alpha := addLedgerProject(t, f.d.Registry, "alpha", "repo:github.com/acme/alpha")
	beta := addLedgerProject(t, f.d.Registry, "beta", "repo:github.com/acme/beta")
	loaded := func(approved bool) func() bool {
		return func() bool {
			view := f.d.extensionsView()
			count := 0
			for _, ext := range view.Extensions {
				if ext.State == "loaded" && (len(ext.Capabilities) > 0) == approved {
					count++
				}
			}
			return view.Host == "running" && count == 2
		}
	}
	eventually(t, "both extensions load", loaded(false))
	for _, id := range []string{"granted", "ungranted"} {
		if response, body := f.request(t, http.MethodPost, "/api/v1/extensions", "secret", map[string]string{"action": "approve", "id": id}); response.StatusCode != http.StatusOK {
			t.Fatalf("approve %s answered %d %s", id, response.StatusCode, body)
		}
	}
	grant := func(id string, projects ...string) {
		t.Helper()
		if response, body := f.request(t, http.MethodPost, "/api/v1/extensions", "secret", map[string]any{"action": "ledgers", "id": id, "add": projects}); response.StatusCode != http.StatusOK {
			t.Fatalf("grant %s %v answered %d %s", id, projects, response.StatusCode, body)
		}
	}
	grant("granted", "alpha")
	grant("ungranted", "beta")
	eventually(t, "both extensions load approved", loaded(true))

	if added := f.callExtension(t, "granted", "add", map[string]string{"project": "alpha", "text": "first"}); !strings.Contains(string(added), `"readback"`) {
		t.Fatalf("add in alpha = %s", added)
	}
	type seenRow struct {
		Type    string `json:"type"`
		Project string `json:"project"`
	}
	seen := func(id string) []seenRow {
		var rows []seenRow
		if err := json.Unmarshal(f.callExtension(t, id, "seen", nil), &rows); err != nil {
			t.Fatal(err)
		}
		return rows
	}
	eventually(t, "the granted extension hears alpha change", func() bool {
		rows := seen("granted")
		return len(rows) > 0 && rows[0].Project == alpha.key
	})
	if added := f.callExtension(t, "ungranted", "add", map[string]string{"project": "beta", "text": "second"}); !strings.Contains(string(added), `"readback"`) {
		t.Fatalf("add in beta = %s", added)
	}
	eventually(t, "the extension granted beta hears beta change", func() bool {
		return len(seen("ungranted")) > 0
	})
	for _, row := range seen("ungranted") {
		if row.Project != beta.key {
			t.Fatalf("an extension holding read.all but not granted alpha heard %+v", row)
		}
	}
	for _, row := range seen("granted") {
		if row.Project != alpha.key {
			t.Fatalf("the extension granted alpha heard %+v", row)
		}
	}
}
