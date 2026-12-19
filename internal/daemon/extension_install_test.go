package daemon

import (
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/extension"
	"github.com/zm2231/agenthail/internal/gitstore"
	"github.com/zm2231/agenthail/internal/ledger"
)

type fakeLinear struct {
	mu             sync.Mutex
	state          string
	updated        time.Time
	authorizations []string
	operations     []string
	created        []string
}

var fakeLinearStates = []map[string]string{
	{"id": "s-backlog", "name": "Backlog", "type": "backlog"},
	{"id": "s-todo", "name": "Todo", "type": "unstarted"},
	{"id": "s-progress", "name": "In Progress", "type": "started"},
	{"id": "s-review", "name": "In Review", "type": "started"},
	{"id": "s-done", "name": "Done", "type": "completed"},
	{"id": "s-canceled", "name": "Canceled", "type": "canceled"},
}

func (f *fakeLinear) move(state string) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.state, f.updated = state, time.Now().Add(time.Second)
}

func (f *fakeLinear) issue() map[string]any {
	name := ""
	for _, s := range fakeLinearStates {
		if s["id"] == f.state {
			name = s["name"]
		}
	}
	return map[string]any{"id": "issue-1", "identifier": "ACME-1", "title": "Parse dates", "description": "", "url": "https://linear.app/acme/issue/ACME-1/parse-dates",
		"updatedAt": f.updated.UTC().Format(time.RFC3339Nano), "team": map[string]string{"id": "team-1"}, "state": map[string]string{"id": f.state, "name": name},
		"comments": map[string]any{"nodes": []any{}}}
}

func (f *fakeLinear) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	var body struct {
		Operation string         `json:"operationName"`
		Variables map[string]any `json:"variables"`
	}
	_ = json.NewDecoder(r.Body).Decode(&body)
	f.mu.Lock()
	defer f.mu.Unlock()
	f.authorizations = append(f.authorizations, r.Header.Get("Authorization"))
	f.operations = append(f.operations, body.Operation)
	team := map[string]any{"id": "team-1", "key": "ACME", "states": map[string]any{"nodes": fakeLinearStates}}
	data := map[string]any{}
	switch body.Operation {
	case "LinearTeams":
		data["teams"] = map[string]any{"nodes": []any{team}}
	case "LinearIssue":
		data["issue"] = f.issue()
	case "LinearPresence", "LinearIssues":
		nodes := []any{}
		if ids, _ := body.Variables["ids"].([]any); slices.Contains(ids, any("issue-1")) {
			issue := f.issue()
			if body.Operation == "LinearPresence" {
				issue = map[string]any{"id": issue["id"], "trashed": nil, "updatedAt": issue["updatedAt"]}
			}
			nodes = append(nodes, issue)
		}
		data["issues"] = map[string]any{"nodes": nodes, "pageInfo": map[string]any{"hasNextPage": false}}
	case "LinearSetState":
		f.state, f.updated = body.Variables["state"].(string), time.Now()
		data["issueUpdate"] = map[string]any{"success": true}
	case "LinearAttach":
		data["attachmentCreate"] = map[string]any{"success": true}
	case "LinearCreate":
		input, _ := body.Variables["input"].(map[string]any)
		f.created = append(f.created, fmt.Sprint(input["title"]))
		n := len(f.created) + 1
		data["issueCreate"] = map[string]any{"success": true, "issue": map[string]any{"id": fmt.Sprintf("issue-%d", n), "identifier": fmt.Sprintf("ACME-%d", n), "title": input["title"],
			"url": fmt.Sprintf("https://linear.app/acme/issue/ACME-%d/x", n), "updatedAt": time.Now().UTC().Format(time.RFC3339Nano), "team": map[string]string{"id": "team-1"},
			"state": map[string]string{"id": "s-backlog", "name": "Backlog"}, "comments": map[string]any{"nodes": []any{}}}}
	default:
		w.WriteHeader(http.StatusBadRequest)
		return
	}
	_ = json.NewEncoder(w).Encode(map[string]any{"data": data})
}

func TestTheShippedLinearExtensionInstallsInertAndSyncsAGrantedProjectWithLinear(t *testing.T) {
	const key = "lin_api_fixture_51ac"
	linear := &fakeLinear{state: "s-backlog", updated: time.Now().Add(-time.Hour)}
	upstream := httptest.NewServer(linear)
	t.Cleanup(upstream.Close)

	home := extensionTestHome(t)
	if err := os.MkdirAll(extension.Workspace(home), 0o700); err != nil {
		t.Fatal(err)
	}
	f := startExtensionDaemon(t, home, extensionDaemonOptions{})
	t.Cleanup(f.d.extensions.mounts.close)
	eventually(t, "the extension host runs", func() bool { return f.d.extensionsView().Host == "running" })

	if response, body := f.request(t, http.MethodPost, "/api/v1/extensions", "secret", map[string]string{"action": "install", "id": "elsewhere"}); response.StatusCode != http.StatusBadRequest || !strings.Contains(string(body), "linear") {
		t.Fatalf("installing an extension Agenthail does not ship answered %d %s", response.StatusCode, body)
	}
	if response, body := f.request(t, http.MethodPost, "/api/v1/extensions", "secret", map[string]string{"action": "install", "id": "linear"}); response.StatusCode != http.StatusOK {
		t.Fatalf("install answered %d %s", response.StatusCode, body)
	}
	dir := filepath.Join(extension.Workspace(home), "linear")
	for _, name := range []string{"extension.json", "server.ts", "ui.html", "lib/sync.ts"} {
		if _, err := os.Stat(filepath.Join(dir, name)); err != nil {
			t.Fatalf("install left out %s: %v", name, err)
		}
	}
	if _, err := os.Stat(filepath.Join(dir, "test")); !os.IsNotExist(err) {
		t.Fatalf("install copied the extension's tests: %v", err)
	}
	history, err := f.d.extensionHistory()
	if err != nil {
		t.Fatal(err)
	}
	changes, err := history.Log(5, "HEAD", "linear")
	if err != nil || len(changes) != 1 || changes[0].Author != gitstore.Agenthail {
		t.Fatalf("the install is not recorded as Agenthail's change: %+v %v", changes, err)
	}
	if response, _ := f.request(t, http.MethodPost, "/api/v1/extensions", "secret", map[string]string{"action": "install", "id": "linear"}); response.StatusCode != http.StatusOK {
		t.Fatal("installing again failed")
	}
	if again, _ := history.Log(5, "HEAD", "linear"); len(again) != 1 {
		t.Fatalf("installing an unchanged extension again recorded a change: %+v", again)
	}
	var installed extensionView
	eventually(t, "the installed extension loads", func() bool {
		for _, ext := range f.d.extensionsView().Extensions {
			if ext.ID == "linear" {
				installed = ext
			}
		}
		return installed.State == "loaded"
	})
	if len(installed.Capabilities) != 0 || len(installed.Pending) != 1 || installed.Pending[0] != extension.LedgerCapability || installed.Mounts[0].State != "pending" {
		t.Fatalf("the installed extension holds something before approval: %+v", installed)
	}

	manifest, err := os.ReadFile(filepath.Join(dir, "extension.json"))
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "extension.json"), []byte(strings.Replace(string(manifest), "https://api.linear.app", upstream.URL, 1)), 0o600); err != nil {
		t.Fatal(err)
	}
	alpha := addLedgerProject(t, f.d.Registry, "alpha", "repo:example.com/acme/alpha")
	worker := alpha.session(t, f.d.Registry, "worker")
	added, err := f.d.ledgerStore().Work(ledger.WorkRequest{ProjectKey: alpha.key, SessionID: worker.ID, Action: ledger.WorkAdd, Text: "Parse dates", Fields: ledger.WorkFields{Type: "task", Priority: "P2", Labels: []string{"linear"}}}, time.Now())
	if err != nil {
		t.Fatal(err)
	}
	keyFile := filepath.Join(t.TempDir(), "key")
	if err := os.WriteFile(keyFile, []byte(key+"\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	for _, step := range []map[string]any{
		{"action": "reload"},
		{"action": "approve", "id": "linear"},
		{"action": "key", "id": "linear", "mount": "api", "key": map[string]string{"file": keyFile}},
		{"action": "ledgers", "id": "linear", "add": []string{"alpha"}},
	} {
		if response, body := f.request(t, http.MethodPost, "/api/v1/extensions", "secret", step); response.StatusCode != http.StatusOK {
			t.Fatalf("%v answered %d %s", step, response.StatusCode, body)
		}
	}
	call := func(action string, input any) json.RawMessage {
		t.Helper()
		return f.callExtension(t, "linear", action, input)
	}
	call("configure", map[string]string{"project": "alpha", "teamKey": "ACME"})
	call("link", map[string]string{"project": "alpha", "item": added.Item.ID, "issue": "ACME-1"})
	linear.mu.Lock()
	state, authorizations := linear.state, strings.Join(linear.authorizations, ",")
	linear.mu.Unlock()
	if state != "s-todo" {
		t.Fatalf("linking an open shareable item left the issue in %s", state)
	}
	if strings.Contains(authorizations, "Bearer") || !strings.Contains(authorizations, key) {
		t.Fatalf("Linear got Authorization %q, want the key alone", authorizations)
	}

	linear.move("s-canceled")
	call("sync", map[string]string{"project": "alpha"})
	board, err := f.d.ledgerStore().Board(alpha.key)
	if err != nil {
		t.Fatal(err)
	}
	item, _ := board.WorkItem(added.Item.ID)
	if item.State != ledger.WorkClosed || !slices.Contains(item.Labels, "linear:acme-1") {
		t.Fatalf("after Linear canceled the issue the item is %s with %v", item.State, item.Labels)
	}

	addShareable := func(text string, at time.Time) {
		t.Helper()
		if _, err := f.d.ledgerStore().Work(ledger.WorkRequest{ProjectKey: alpha.key, SessionID: worker.ID, Action: ledger.WorkAdd, Text: text, Fields: ledger.WorkFields{Type: "task", Priority: "P2", Labels: []string{"linear"}}}, at); err != nil {
			t.Fatal(err)
		}
	}
	addShareable("Already there", time.Now().Add(-time.Minute))
	call("configure", map[string]any{"project": "alpha", "teamKey": "ACME", "create": []map[string]string{{"feature": "*"}}})
	addShareable("Added after the rule", time.Now().Add(2*time.Second))
	call("sync", map[string]string{"project": "alpha"})
	linear.mu.Lock()
	created := slices.Clone(linear.created)
	linear.mu.Unlock()
	if !slices.Equal(created, []string{"Added after the rule"}) {
		t.Fatalf("a create rule for any item created %v, want only the item added after it", created)
	}
}
