package httpgzip

import (
	"bufio"
	"compress/gzip"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"testing"
	"time"
)

var longJSON = `{"rows":"` + strings.Repeat("row ", 1000) + `"}`

func serve(t *testing.T, handler http.HandlerFunc) *httptest.Server {
	t.Helper()
	server := httptest.NewServer(Responses(handler))
	t.Cleanup(server.Close)
	return server
}

// remote asks as a client Tailscale Serve forwards for, which decodes nothing
// by itself, so a test sees the bytes sent.
func remote(t *testing.T, server *httptest.Server, header map[string]string) *http.Response {
	t.Helper()
	request, err := http.NewRequest(http.MethodGet, server.URL, nil)
	if err != nil {
		t.Fatal(err)
	}
	request.Header.Set("X-Forwarded-For", "100.64.0.7")
	request.Header.Set("Accept-Encoding", "gzip")
	for name, value := range header {
		request.Header.Set(name, value)
	}
	response, err := server.Client().Do(request)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { response.Body.Close() })
	return response
}

func body(t *testing.T, response *http.Response) string {
	t.Helper()
	reader := io.Reader(response.Body)
	if response.Header.Get("Content-Encoding") == "gzip" {
		decoded, err := gzip.NewReader(response.Body)
		if err != nil {
			t.Fatal(err)
		}
		reader = decoded
	}
	read, err := io.ReadAll(reader)
	if err != nil {
		t.Fatal(err)
	}
	return string(read)
}

func TestOnlyJSONWorthCompressingIsCompressedAndEveryBodyDecodesUnchanged(t *testing.T) {
	for name, test := range map[string]struct {
		header     map[string]string
		body       string
		pieces     int
		request    map[string]string
		compressed bool
	}{
		"long JSON":                {header: map[string]string{"Content-Type": "application/json; charset=utf-8"}, body: longJSON, compressed: true},
		"long JSON with a length":  {header: map[string]string{"Content-Type": "application/json", "Content-Length": fmt.Sprint(len(longJSON))}, body: longJSON, compressed: true},
		"long JSON in pieces":      {header: map[string]string{"Content-Type": "application/json"}, body: longJSON, pieces: 100, compressed: true},
		"short JSON":               {header: map[string]string{"Content-Type": "application/json"}, body: `{"ok":true}`},
		"short JSON in pieces":     {header: map[string]string{"Content-Type": "application/json"}, body: `{"ok":true}`, pieces: 3},
		"page":                     {header: map[string]string{"Content-Type": "text/html"}, body: longJSON},
		"image":                    {header: map[string]string{"Content-Type": "image/png"}, body: longJSON},
		"no type":                  {body: longJSON},
		"downloaded JSON file":     {header: map[string]string{"Content-Type": "application/json", "Content-Disposition": "attachment"}, body: longJSON},
		"file served in ranges":    {header: map[string]string{"Content-Type": "application/json", "Accept-Ranges": "bytes"}, body: longJSON},
		"already encoded JSON":     {header: map[string]string{"Content-Type": "application/json", "Content-Encoding": "br"}, body: longJSON},
		"range request":            {header: map[string]string{"Content-Type": "application/json"}, body: longJSON, request: map[string]string{"Range": "bytes=0-9"}},
		"client without gzip":      {header: map[string]string{"Content-Type": "application/json"}, body: longJSON, request: map[string]string{"Accept-Encoding": "identity"}},
		"client that refuses gzip": {header: map[string]string{"Content-Type": "application/json"}, body: longJSON, request: map[string]string{"Accept-Encoding": "br, gzip;q=0"}},
		"browser":                  {header: map[string]string{"Content-Type": "application/json"}, body: longJSON, request: map[string]string{"Accept-Encoding": "gzip, deflate, br, zstd"}, compressed: true},
		"same computer":            {header: map[string]string{"Content-Type": "application/json"}, body: longJSON, request: map[string]string{"X-Forwarded-For": ""}},
	} {
		t.Run(name, func(t *testing.T) {
			server := serve(t, func(w http.ResponseWriter, r *http.Request) {
				for name, value := range test.header {
					w.Header().Set(name, value)
				}
				w.WriteHeader(http.StatusAccepted)
				size := len(test.body)
				if test.pieces > 0 {
					size = len(test.body)/test.pieces + 1
				}
				for rest := test.body; rest != ""; {
					piece := rest[:min(size, len(rest))]
					if n, err := io.WriteString(w, piece); n != len(piece) || err != nil {
						t.Errorf("write returned %d, %v", n, err)
					}
					rest = rest[len(piece):]
				}
			})
			response := remote(t, server, test.request)
			want := test.header["Content-Encoding"]
			if test.compressed {
				want = "gzip"
			}
			if got := response.Header.Get("Content-Encoding"); got != want {
				t.Fatalf("Content-Encoding = %q, want %q", got, want)
			}
			if response.StatusCode != http.StatusAccepted || response.Header.Get("Vary") != "Accept-Encoding" {
				t.Fatalf("status = %d, headers = %v", response.StatusCode, response.Header)
			}
			if response.ContentLength > 0 && test.compressed && response.ContentLength >= int64(len(test.body)) {
				t.Fatalf("a compressed answer kept the length %d", response.ContentLength)
			}
			if got := body(t, response); got != test.body {
				t.Fatalf("decoded body = %q", got)
			}
		})
	}
}

func TestEachFlushedEventReachesTheClientBeforeTheNextIsWritten(t *testing.T) {
	next := make(chan string)
	server := serve(t, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "text/event-stream")
		if _, ok := w.(http.Flusher); !ok {
			t.Error("the stream has no http.Flusher")
		}
		for event := range next {
			io.WriteString(w, event)
			if err := http.NewResponseController(w).Flush(); err != nil {
				t.Errorf("flush: %v", err)
			}
		}
	})
	events := []string{": connected\n\n", "data: 1\n\n", "data: " + strings.Repeat("long ", 20000) + "\n\n", ": keepalive\n\n", "data: 2\n\n"}
	first := make(chan struct{})
	go func() { next <- events[0]; close(first) }()
	response := remote(t, server, nil)
	<-first
	if response.Header.Get("Content-Encoding") != "gzip" {
		t.Fatalf("the stream is not compressed: %v", response.Header)
	}
	decoded, err := gzip.NewReader(response.Body)
	if err != nil {
		t.Fatal(err)
	}
	reader := bufio.NewReader(decoded)
	for index, want := range events {
		if index > 0 {
			next <- want
		}
		got := make(chan string, 1)
		go func() {
			read := make([]byte, len(want))
			_, _ = io.ReadFull(reader, read)
			got <- string(read)
		}()
		select {
		case read := <-got:
			if read != want {
				t.Fatalf("event %d = %.40q", index, read)
			}
		case <-time.After(5 * time.Second):
			t.Fatalf("event %d waited in a buffer", index)
		}
	}
	close(next)
}

func TestAHeldTagStillMatchesOnceItsBodyWasCompressed(t *testing.T) {
	const strong = `"tag-1"`
	server := serve(t, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("ETag", strong)
		if r.Header.Get("If-None-Match") == strong {
			w.WriteHeader(http.StatusNotModified)
			return
		}
		w.Header().Set("Content-Type", "application/json")
		io.WriteString(w, longJSON)
	})
	plain := remote(t, server, map[string]string{"Accept-Encoding": "identity"})
	if got := plain.Header.Get("ETag"); got != strong {
		t.Fatalf("an uncompressed answer has ETag %s", got)
	}
	tag := remote(t, server, nil).Header.Get("ETag")
	if tag != "W/"+strong {
		t.Fatalf("a compressed answer has ETag %s, but its bytes differ from the uncompressed one", tag)
	}
	for _, held := range []string{strong, tag} {
		again := remote(t, server, map[string]string{"If-None-Match": held})
		if again.StatusCode != http.StatusNotModified || again.Header.Get("ETag") != held || again.Header.Get("Content-Encoding") != "" || body(t, again) != "" {
			t.Fatalf("a client holding %s got %d %v", held, again.StatusCode, again.Header)
		}
	}
	if again := remote(t, server, map[string]string{"If-None-Match": tag, "Accept-Encoding": "identity"}); again.StatusCode != http.StatusNotModified {
		t.Fatalf("a client holding %s that stopped asking for gzip got %d", tag, again.StatusCode)
	}
}

func TestAStreamHandlerLearnsThatItsClientStoppedReading(t *testing.T) {
	failed := make(chan error, 1)
	server := serve(t, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "text/event-stream")
		control := http.NewResponseController(w)
		if err := control.SetWriteDeadline(time.Now().Add(-time.Second)); err != nil {
			failed <- fmt.Errorf("set the write deadline: %w", err)
			return
		}
		io.WriteString(w, "data: 1\n\n")
		failed <- control.Flush()
	})
	request, _ := http.NewRequest(http.MethodGet, server.URL, nil)
	request.Header.Set("X-Forwarded-For", "100.64.0.7")
	if response, err := server.Client().Do(request); err == nil {
		response.Body.Close()
	}
	if err := <-failed; !errors.Is(err, os.ErrDeadlineExceeded) {
		t.Fatalf("flush past the deadline returned %v", err)
	}
}

func TestAHandlerThatPanicsLeavesItsBodyIncomplete(t *testing.T) {
	server := serve(t, func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		io.WriteString(w, longJSON)
		_ = http.NewResponseController(w).Flush()
		panic(http.ErrAbortHandler)
	})
	decoded, err := gzip.NewReader(remote(t, server, nil).Body)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := io.ReadAll(decoded); err == nil {
		t.Fatal("a body cut short by a panic read as complete")
	}
}

func TestAnUpgradedConnectionIsHandedOver(t *testing.T) {
	server := serve(t, func(w http.ResponseWriter, r *http.Request) {
		conn, _, err := w.(http.Hijacker).Hijack()
		if err != nil {
			t.Error(err)
			return
		}
		defer conn.Close()
		io.WriteString(conn, "HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: echo\r\n\r\nhello")
	})
	response := remote(t, server, map[string]string{"Connection": "Upgrade", "Upgrade": "echo"})
	if got := body(t, response); response.StatusCode != http.StatusSwitchingProtocols || got != "hello" {
		t.Fatalf("status = %d, body = %q", response.StatusCode, got)
	}
}
