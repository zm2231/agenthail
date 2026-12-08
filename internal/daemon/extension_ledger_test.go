package daemon

import (
	"encoding/json"
	"net/http"
	"strings"
	"testing"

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
	added := f.ledgerCall(t, "write", map[string]any{"project": "alpha", "op": "work", "request": map[string]any{"action": "add", "text": "imported from the tracker", "fields": map[string]any{"type": "task", "priority": "P2", "labels": []string{"tracker"}}}})
	var result ledger.WorkResult
	if added.Code != "" || json.Unmarshal(added.Result, &result) != nil || result.Item.ID == "" {
		t.Fatalf("an add in a granted project = %+v", added)
	}
	item := result.Item.ID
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
