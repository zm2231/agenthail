package sse

import (
	"bufio"
	"context"
	"net/http"
	"net/http/httptest"
	"os"
	"sync"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/httpgzip"
)

// wedgedClient is a stream whose reader has stopped: a write blocks until the
// connection's write deadline passes, as on a socket whose buffers are full.
type wedgedClient struct {
	header   http.Header
	mu       sync.Mutex
	deadline time.Time
	set      chan struct{}
	stop     chan struct{}
}

func (c *wedgedClient) Header() http.Header { return c.header }
func (c *wedgedClient) WriteHeader(int)     {}
func (c *wedgedClient) Flush()              {}

func (c *wedgedClient) SetWriteDeadline(deadline time.Time) error {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.deadline = deadline
	select {
	case c.set <- struct{}{}:
	default:
	}
	return nil
}

func (c *wedgedClient) Write([]byte) (int, error) {
	for {
		c.mu.Lock()
		deadline := c.deadline
		c.mu.Unlock()
		var expired <-chan time.Time
		if !deadline.IsZero() {
			expired = time.After(time.Until(deadline))
		}
		select {
		case <-expired:
			return 0, os.ErrDeadlineExceeded
		case <-c.set:
		case <-c.stop:
			return 0, os.ErrClosed
		}
	}
}

func TestAStreamWhoseClientStopsReadingEnds(t *testing.T) {
	keepalive, wait := keepalivePeriod, writeWait
	keepalivePeriod, writeWait = 10*time.Millisecond, 50*time.Millisecond
	t.Cleanup(func() { keepalivePeriod, writeWait = keepalive, wait })
	client := &wedgedClient{header: http.Header{}, set: make(chan struct{}, 1), stop: make(chan struct{})}
	t.Cleanup(func() { close(client.stop) })
	ended := make(chan struct{})
	go func() {
		defer close(ended)
		Follow(context.Background(), client, make(chan struct{}), func(struct{}, bool) bool { return true }, func() bool { return true })
	}()
	select {
	case <-ended:
	case <-time.After(10 * time.Second):
		t.Fatal("a stream whose client stopped reading was never ended")
	}
}

func TestACompressedStreamStillSendsItsKeepalives(t *testing.T) {
	keepalive := keepalivePeriod
	keepalivePeriod = 10 * time.Millisecond
	t.Cleanup(func() { keepalivePeriod = keepalive })
	server := httptest.NewServer(httpgzip.Responses(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		Open(w)
		Follow(r.Context(), w, make(chan struct{}), func(struct{}, bool) bool { return true }, func() bool { return true })
	})))
	t.Cleanup(server.Close)
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	request, _ := http.NewRequestWithContext(ctx, http.MethodGet, server.URL, nil)
	request.Header.Set("X-Forwarded-For", "100.64.0.7")
	response, err := server.Client().Do(request)
	if err != nil {
		t.Fatal(err)
	}
	defer response.Body.Close()
	if !response.Uncompressed {
		t.Fatalf("the stream was not compressed: %v", response.Header)
	}
	lines := bufio.NewReader(response.Body)
	for _, want := range []string{": connected\n", "\n", ": keepalive\n", "\n", ": keepalive\n"} {
		if line, err := lines.ReadString('\n'); err != nil || line != want {
			t.Fatalf("read %q, %v; want %q", line, err, want)
		}
	}
}
