package daemon

import (
	"bytes"
	"compress/gzip"
	"context"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/sse"
)

func forwardedGet(t *testing.T, target, encoding string, header map[string]string) (*http.Response, []byte) {
	t.Helper()
	request, err := http.NewRequest(http.MethodGet, target, nil)
	if err != nil {
		t.Fatal(err)
	}
	request.Header.Set("Authorization", "Bearer "+dashboardTestToken)
	request.Header.Set("X-Forwarded-For", "100.64.0.7")
	request.Header.Set("Accept-Encoding", encoding)
	for name, value := range header {
		request.Header.Set(name, value)
	}
	response, err := http.DefaultClient.Do(request)
	if err != nil {
		t.Fatal(err)
	}
	defer response.Body.Close()
	body, err := io.ReadAll(response.Body)
	if err != nil {
		t.Fatal(err)
	}
	return response, body
}

func gunzip(t *testing.T, body []byte) []byte {
	t.Helper()
	reader, err := gzip.NewReader(bytes.NewReader(body))
	if err != nil {
		t.Fatal(err)
	}
	decoded, err := io.ReadAll(reader)
	if err != nil {
		t.Fatal(err)
	}
	return decoded
}

func TestThePhonesSnapshotIsCompressedAndItsTagStillAnswers304(t *testing.T) {
	d, _, _, _, _ := daemonFixture(t)
	server := httptest.NewServer(dashboardRouter(d))
	t.Cleanup(server.Close)
	response, body := forwardedGet(t, server.URL+"/api/v1/snapshot", "gzip", nil)
	if response.StatusCode != http.StatusOK || response.Header.Get("Content-Encoding") != "gzip" || response.Header.Get("Vary") != "Accept-Encoding" {
		t.Fatalf("status = %d, headers = %v", response.StatusCode, response.Header)
	}
	if !json.Valid(gunzip(t, body)) {
		t.Fatal("the decoded snapshot is not JSON")
	}
	again, _ := forwardedGet(t, server.URL+"/api/v1/snapshot", "gzip", map[string]string{"If-None-Match": response.Header.Get("ETag")})
	if again.StatusCode != http.StatusNotModified {
		t.Fatalf("the snapshot's own tag %s answered %d", response.Header.Get("ETag"), again.StatusCode)
	}
}

func TestAPairedHostsCatalogStreamArrivesEventByEventWhetherOrNotItIsCompressed(t *testing.T) {
	for name, compressed := range map[string]bool{"host that compresses": true, "host that does not": false} {
		t.Run(name, func(t *testing.T) {
			pair := pairedWithUncompressedHost
			if compressed {
				pair = pairedFederationWith
			}
			local, remote, record := pair(t, func(*federation) {})
			host, ok := local.daemon.pairedHost(record.ID)
			if !ok {
				t.Fatal("the host is not paired")
			}
			ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
			defer cancel()
			response, err := host.client.Open(ctx, "/api/v1/catalog-events", url.Values{"after": {"0"}}, nil)
			if err != nil {
				t.Fatal(err)
			}
			defer response.Body.Close()
			if response.Uncompressed != compressed {
				t.Fatalf("the stream was compressed: %v, want %v", response.Uncompressed, compressed)
			}
			reader := sse.NewReader(response.Body)
			for _, renamed := range []string{"first name", "second name"} {
				renameRemote(remote, "remote-a", renamed)
				for {
					event, err := reader.Next()
					if err != nil {
						t.Fatalf("waiting for %q: %v", renamed, err)
					}
					if strings.Contains(event.Data, renamed) {
						break
					}
				}
			}
			remote.server.CloseClientConnections()
			for {
				if _, err = reader.Next(); err != nil {
					break
				}
			}
			if errors.Is(err, io.EOF) || ctx.Err() != nil {
				t.Fatalf("a dropped connection read as %v", err)
			}
		})
	}
}

func TestAPairedHostsAnswerRelayedToAClientIsCompressedOnce(t *testing.T) {
	local, remote, record := pairedFederation(t)
	text := strings.Repeat("from vps ", 1000)
	payload, _ := json.Marshal(map[string]any{"itemId": "m1", "version": 1, "op": "upsert", "kind": "text", "role": "assistant", "body": text})
	if _, _, err := remote.reg.AppendSessionJournalEntry(registry.SessionJournalEntry{SessionID: "remote-a", Kind: "text", ProviderKey: "m1", Payload: payload, ObservedAt: time.Now()}, registry.SessionJournalRetention{Count: 8, Bytes: 1 << 20}); err != nil {
		t.Fatal(err)
	}
	server := httptest.NewServer(local.handler)
	t.Cleanup(func() {
		server.CloseClientConnections()
		server.Close()
	})
	target := server.URL + "/api/v1/session?timeline=1&limit=50&id=" + url.QueryEscape(hosts.Qualify(record.ID, "remote-a"))
	plain, want := forwardedGet(t, target, "identity", nil)
	response, body := forwardedGet(t, target, "gzip", nil)
	if plain.StatusCode != http.StatusOK || plain.Header.Get("Content-Encoding") != "" {
		t.Fatalf("uncompressed relay answered %d %v", plain.StatusCode, plain.Header)
	}
	if got := response.Header.Values("Content-Encoding"); len(got) != 1 || got[0] != "gzip" {
		t.Fatalf("Content-Encoding = %v", got)
	}
	if got := gunzip(t, body); !bytes.Equal(got, want) {
		t.Fatalf("relayed body decoded to %.200s, want %.200s", got, want)
	}
}

func TestTheWorkPagesOwnPortCompressesItsEvents(t *testing.T) {
	_, _, _, base := ledgerPageDaemon(t)
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	request, _ := http.NewRequestWithContext(ctx, http.MethodGet, base+"/events?project=proj-widget", nil)
	request.Header.Set("Authorization", "Bearer test-token")
	request.Header.Set("X-Forwarded-For", "100.64.0.7")
	response, err := http.DefaultClient.Do(request)
	if err != nil {
		t.Fatal(err)
	}
	defer response.Body.Close()
	if response.StatusCode != http.StatusOK || !response.Uncompressed {
		t.Fatalf("status = %d, compressed = %v, headers = %v", response.StatusCode, response.Uncompressed, response.Header)
	}
	if event, err := sse.NewReader(response.Body).Next(); err != nil {
		t.Fatalf("first event = %+v, %v", event, err)
	}
}

func TestAMountedAppsJSONIsPassedOnAsTheAppSentIt(t *testing.T) {
	want := `{"rows":"` + strings.Repeat("row ", 1000) + `"}`
	app := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		_, _ = io.WriteString(w, want)
	}))
	t.Cleanup(app.Close)
	f := startMountFixture(t)
	f.declare(t, app.URL)
	f.approve(t)
	response, body := f.call(t, f.mount(t).Port, mountCall{path: "/data", cookie: true, headers: map[string]string{"Accept-Encoding": "gzip", "X-Forwarded-For": "100.64.0.7"}})
	if response.StatusCode != http.StatusOK || response.Header.Get("Content-Encoding") != "" || response.Header.Get("Vary") != "" || body != want {
		t.Fatalf("status = %d, headers = %v, body = %.80q", response.StatusCode, response.Header, body)
	}
}
