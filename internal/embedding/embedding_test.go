package embedding

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"testing"
)

func TestEmbedReturnsUnitVectorsInTheOrderAsked(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path != "/v1/embeddings" {
			http.NotFound(w, r)
			return
		}
		var req request
		if err := json.NewDecoder(r.Body).Decode(&req); err != nil || req.Model != "embed-small" || len(req.Input) != 2 {
			http.Error(w, "bad request", http.StatusBadRequest)
			return
		}
		w.Write([]byte(`{"data":[{"index":1,"embedding":[0,2]},{"index":0,"embedding":[3,4]}]}`))
	}))
	defer server.Close()

	vectors, err := Client{Config: Config{URL: server.URL + "/", Model: "embed-small"}, HTTP: server.Client()}.Embed(context.Background(), []string{"first", "second"})
	if err != nil {
		t.Fatal(err)
	}
	if len(vectors) != 2 || vectors[0][0] != 0.6 || vectors[0][1] != 0.8 || vectors[1][0] != 0 || vectors[1][1] != 1 {
		t.Fatalf("vectors = %v, want [[0.6 0.8] [0 1]]", vectors)
	}
}

func TestTheHoldThresholdDefaultsAndIsChecked(t *testing.T) {
	home := t.TempDir()
	write := func(config string) {
		t.Helper()
		if err := os.MkdirAll(filepath.Join(home, ".agenthail"), 0o700); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(filepath.Join(home, ".agenthail", "config.json"), []byte(config), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	if _, ok, err := LoadConfig(home); ok || err != nil {
		t.Fatalf("no config: ok=%v err=%v", ok, err)
	}
	write(`{"ledgerEmbeddings": {"url": "http://192.0.2.1:8100", "model": "embed-small"}}`)
	if c, ok, err := LoadConfig(home); !ok || err != nil || c.HoldAbove != DefaultHoldAbove {
		t.Fatalf("config = %+v ok=%v err=%v, want the default threshold", c, ok, err)
	}
	for _, threshold := range []string{"0", "1.5"} {
		write(`{"ledgerEmbeddings": {"url": "http://192.0.2.1:8100", "model": "embed-small", "holdAbove": ` + threshold + `}}`)
		if _, ok, err := LoadConfig(home); ok || err == nil {
			t.Fatalf("holdAbove %s: ok=%v err=%v, want refused", threshold, ok, err)
		}
	}
}
