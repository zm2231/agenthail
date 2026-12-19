package daemon

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"

	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/surface"
)

// embeddingsStub puts every text that mentions a port on one axis and the rest on another.
type embeddingsStub struct{ down atomic.Bool }

func (s *embeddingsStub) serve(w http.ResponseWriter, r *http.Request) {
	if s.down.Load() {
		http.Error(w, "overloaded", http.StatusServiceUnavailable)
		return
	}
	var req struct {
		Input []string `json:"input"`
	}
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
		http.Error(w, err.Error(), http.StatusBadRequest)
		return
	}
	var data []string
	for i, text := range req.Input {
		vector := "[0,1]"
		if strings.Contains(strings.ToLower(text), "port") {
			vector = "[1,0]"
		}
		data = append(data, fmt.Sprintf(`{"index":%d,"embedding":%s}`, i, vector))
	}
	fmt.Fprintf(w, `{"data":[%s]}`, strings.Join(data, ","))
}

func similarFixture(t *testing.T) (*Daemon, http.Handler, ledgerProject, string, *embeddingsStub) {
	t.Helper()
	home := t.TempDir()
	t.Setenv("HOME", home)
	stub := &embeddingsStub{}
	server := httptest.NewServer(http.HandlerFunc(stub.serve))
	t.Cleanup(server.Close)
	if err := os.MkdirAll(filepath.Join(home, ".agenthail"), 0o700); err != nil {
		t.Fatal(err)
	}
	config := fmt.Sprintf(`{"ledgerEmbeddings": {"url": %q, "model": "embed-test"}}`, server.URL)
	if err := os.WriteFile(filepath.Join(home, ".agenthail", "config.json"), []byte(config), 0o600); err != nil {
		t.Fatal(err)
	}
	d, r, handler := ledgerDaemon(t)
	d.embedder.http = server.Client()
	p := addLedgerProject(t, r, "proj-similar", "similar-key")
	return d, handler, p, p.session(t, r, "agent-similar").ID, stub
}

func postAdd(t *testing.T, handler http.Handler, req ledger.WorkRequest) (int, string, ledger.WorkResult) {
	t.Helper()
	req.Action = ledger.WorkAdd
	var result ledger.WorkResult
	code, body := ledgerWrite(t, handler, "/api/v1/ledger/work", req, &result)
	return code, body, result
}

func TestAnAgentsAddThatRepeatsAClosedItemWaitsUntilItSaysItIsNew(t *testing.T) {
	d, handler, p, agent, _ := similarFixture(t)
	code, body, first := postAdd(t, handler, ledger.WorkRequest{ProjectKey: p.key, SessionID: agent, Text: "Test daemon frees its port and rebinds it"})
	if code != http.StatusOK {
		t.Fatalf("first add: %d %s", code, body)
	}
	if code, body := ledgerWrite(t, handler, "/api/v1/ledger/work", ledger.WorkRequest{ProjectKey: p.key, SessionID: agent, Action: ledger.WorkClose, ItemID: first.Item.ID, Reason: "wontfix: the helper is retired"}, nil); code != http.StatusOK {
		t.Fatalf("close: %d %s", code, body)
	}
	d.embedDirty(context.Background())

	repeat := ledger.WorkRequest{ProjectKey: p.key, SessionID: agent, Text: "CLI test loses its port under load"}
	code, body, _ = postAdd(t, handler, repeat)
	if code != http.StatusConflict || !strings.Contains(body, "similar_items") || !strings.Contains(body, first.Item.ID+"  closed") || !strings.Contains(body, "wontfix: the helper is retired") || !strings.Contains(body, "confirmNew") {
		t.Fatalf("repeat add: %d %s; want it held, naming the closed item and its reason", code, body)
	}
	board, err := p.store.Board(p.key)
	if err != nil || len(board.WorkItems()) != 1 {
		t.Fatalf("items after a held add: %d, %v; want only the first", len(board.WorkItems()), err)
	}

	repeat.ConfirmNew = true
	code, body, added := postAdd(t, handler, repeat)
	if code != http.StatusOK || len(added.Similar) == 0 || added.Similar[0].ID != first.Item.ID || added.Similar[0].Similarity < 0.99 {
		t.Fatalf("confirmed add: %d %s; want it added, showing the closed item", code, body)
	}

	person := ledger.WorkRequest{ProjectKey: p.key, SessionID: surface.PersonSessionID, Text: "Another port that is freed and rebound"}
	if code, body, shown := postAdd(t, handler, person); code != http.StatusOK || len(shown.Similar) == 0 {
		t.Fatalf("the person's add: %d %s; want it added with matches shown", code, body)
	}

}

func TestAnAddFallsBackToKeywordsWhenTheEmbeddingsEndpointFails(t *testing.T) {
	d, handler, p, agent, stub := similarFixture(t)
	_, _, first := postAdd(t, handler, ledger.WorkRequest{ProjectKey: p.key, SessionID: agent, Text: "Test daemon frees its port and rebinds it"})
	d.embedDirty(context.Background())
	stub.down.Store(true)

	code, body, added := postAdd(t, handler, ledger.WorkRequest{ProjectKey: p.key, SessionID: agent, Text: "Daemon test rebinds a freed port"})
	if code != http.StatusOK || len(added.Similar) != 1 || added.Similar[0].ID != first.Item.ID || added.Similar[0].Similarity != 0 {
		t.Fatalf("add with the endpoint down: %d %s; want it added with the keyword match shown", code, body)
	}
}

func TestAStepIsNotHeldForResemblingItsParent(t *testing.T) {
	d, handler, p, agent, _ := similarFixture(t)
	_, _, parent := postAdd(t, handler, ledger.WorkRequest{ProjectKey: p.key, SessionID: agent, Text: "Hold port reservations until bind"})
	d.embedDirty(context.Background())

	code, body, step := postAdd(t, handler, ledger.WorkRequest{ProjectKey: p.key, SessionID: agent, Text: "Pass the held port to the test daemon", Fields: ledger.WorkFields{Parent: parent.Item.ID}})
	if code != http.StatusOK || len(step.Similar) != 1 || step.Similar[0].ID != parent.Item.ID {
		t.Fatalf("a step: %d %s; want it added, showing its parent", code, body)
	}
}
