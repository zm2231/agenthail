package cli

import (
	"bytes"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/zm2231/agenthail/internal/daemonapi"
)

func TestTakingTheOwnersVersionSaysWhatLeavesAndAsksFirst(t *testing.T) {
	for answer, goes := range map[string]bool{"y\n": true, "n\n": false, "": false} {
		var sent []daemonapi.LedgerAcceptOwnerRequest
		server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			var request daemonapi.LedgerAcceptOwnerRequest
			_ = json.NewDecoder(r.Body).Decode(&request)
			sent = append(sent, request)
			_ = json.NewEncoder(w).Encode(daemonapi.LedgerAcceptOwnerResult{ProjectKey: request.ProjectKey, OwnerName: "studio", First: 9, Events: 3, File: "/kept/widget-9-ab.jsonl", Done: request.File != ""})
		}))
		app := &App{catalogDaemonRunning: func() bool { return true }, daemonAPIOverride: func() (*daemonAPIClient, error) {
			return &daemonAPIClient{baseURL: server.URL, httpClient: server.Client()}, nil
		}}
		var out bytes.Buffer
		if err := app.ledgerAcceptOwner("repo:github.com/example/widget", strings.NewReader(answer), &out); err != nil {
			t.Fatal(err)
		}
		server.Close()
		if !strings.Contains(out.String(), "3 events") || !strings.Contains(out.String(), "/kept/widget-9-ab.jsonl") {
			t.Fatalf("asked without saying what leaves: %s", out.String())
		}
		if went := len(sent) == 2 && sent[1].File == "/kept/widget-9-ab.jsonl"; went != goes || !goes && len(sent) != 1 {
			t.Fatalf("answer %q sent %+v", answer, sent)
		}
	}
}
