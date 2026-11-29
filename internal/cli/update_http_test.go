package cli

import (
	"bytes"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

const testUpdateIdle = 200 * time.Millisecond

func slowDownloadDeps() *updateDeps {
	return &updateDeps{client: newUpdateClient(testUpdateIdle), idleTimeout: testUpdateIdle}
}

func TestUpdateDownloadOutlastsIdleLimitWhileBytesKeepArriving(t *testing.T) {
	chunk := bytes.Repeat([]byte("x"), 1024)
	const chunks = 12
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		for range chunks {
			w.Write(chunk)
			w.(http.Flusher).Flush()
			time.Sleep(testUpdateIdle / 2)
		}
	}))
	defer server.Close()
	destination := filepath.Join(t.TempDir(), "archive")
	started := time.Now()
	if err := downloadAsset(slowDownloadDeps(), server.URL, destination, 1<<20); err != nil {
		t.Fatal(err)
	}
	if elapsed := time.Since(started); elapsed < 2*testUpdateIdle {
		t.Fatalf("download took %s; the test needs it to outlast the idle limit", elapsed)
	}
	data, err := os.ReadFile(destination)
	if err != nil {
		t.Fatal(err)
	}
	if len(data) != chunks*len(chunk) {
		t.Fatalf("downloaded %d bytes, want %d", len(data), chunks*len(chunk))
	}
}

func TestUpdateDownloadFailsWhenTheServerGoesQuiet(t *testing.T) {
	for _, tc := range []struct {
		name  string
		serve func(http.ResponseWriter, *http.Request)
		want  string
	}{
		{
			name: "body stalls",
			serve: func(w http.ResponseWriter, r *http.Request) {
				w.Write([]byte("partial"))
				w.(http.Flusher).Flush()
				<-r.Context().Done()
			},
			want: "no data received for 200ms",
		},
		{
			name:  "headers never arrive",
			serve: func(w http.ResponseWriter, r *http.Request) { <-r.Context().Done() },
			want:  "timeout awaiting response headers",
		},
	} {
		t.Run(tc.name, func(t *testing.T) {
			server := httptest.NewServer(http.HandlerFunc(tc.serve))
			defer server.Close()
			started := time.Now()
			err := downloadAsset(slowDownloadDeps(), server.URL, filepath.Join(t.TempDir(), "archive"), 1<<20)
			if err == nil || !strings.Contains(err.Error(), tc.want) {
				t.Fatalf("err=%v, want %q", err, tc.want)
			}
			if elapsed := time.Since(started); elapsed > 5*time.Second {
				t.Fatalf("gave up after %s", elapsed)
			}
		})
	}
}

func TestUpdateDownloadIgnoresTimeTheCallerSpendsBetweenReads(t *testing.T) {
	body := bytes.Repeat([]byte("x"), 4096)
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Write(body)
	}))
	defer server.Close()
	response, err := updateGet(slowDownloadDeps(), server.URL, nil)
	if err != nil {
		t.Fatal(err)
	}
	defer response.Body.Close()
	buffer := make([]byte, 1024)
	total := 0
	for {
		n, err := response.Body.Read(buffer)
		total += n
		if err == io.EOF {
			break
		}
		if err != nil {
			t.Fatalf("read after %d bytes: %v", total, err)
		}
		time.Sleep(testUpdateIdle * 3 / 2)
	}
	if total != len(body) {
		t.Fatalf("read %d bytes, want %d", total, len(body))
	}
}
