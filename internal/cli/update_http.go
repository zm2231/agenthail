package cli

import (
	"context"
	"fmt"
	"io"
	"net/http"
	"sync"
	"time"
)

// No whole-request limit: a release archive on a slow link takes minutes.
const (
	updateHeaderTimeout = 30 * time.Second
	updateIdleTimeout   = 30 * time.Second
)

func newUpdateClient(headerTimeout time.Duration) *http.Client {
	transport := http.DefaultTransport.(*http.Transport).Clone()
	transport.ResponseHeaderTimeout = headerTimeout
	return &http.Client{Transport: transport}
}

func updateGet(deps *updateDeps, url string, header http.Header) (*http.Response, error) {
	ctx, cancel := context.WithCancel(context.Background())
	request, err := http.NewRequestWithContext(ctx, http.MethodGet, url, nil)
	if err != nil {
		cancel()
		return nil, err
	}
	for name, values := range header {
		request.Header[name] = values
	}
	request.Header.Set("User-Agent", "agenthail-updater")
	response, err := deps.client.Do(request)
	if err != nil {
		cancel()
		return nil, err
	}
	body := &idleBody{body: response.Body, idle: deps.idleTimeout, cancel: cancel}
	body.timer = time.AfterFunc(body.idle, body.check)
	response.Body = body
	return response, nil
}

// idleBody measures idle time only while a Read is waiting on the network, so
// a caller that is slow between reads is never taken for a stalled server.
type idleBody struct {
	body    io.ReadCloser
	idle    time.Duration
	cancel  context.CancelFunc
	mu      sync.Mutex
	timer   *time.Timer
	waiting time.Time
	stalled bool
	closed  bool
}

func (b *idleBody) check() {
	b.mu.Lock()
	defer b.mu.Unlock()
	if b.closed {
		return
	}
	if b.waiting.IsZero() {
		b.timer.Reset(b.idle)
		return
	}
	if waited := time.Since(b.waiting); waited < b.idle {
		b.timer.Reset(b.idle - waited)
		return
	}
	b.stalled = true
	b.cancel()
}

func (b *idleBody) Read(p []byte) (int, error) {
	b.mu.Lock()
	b.waiting = time.Now()
	b.mu.Unlock()
	n, err := b.body.Read(p)
	b.mu.Lock()
	defer b.mu.Unlock()
	b.waiting = time.Time{}
	if b.stalled {
		return n, fmt.Errorf("no data received for %s", b.idle)
	}
	return n, err
}

func (b *idleBody) Close() error {
	b.mu.Lock()
	b.closed = true
	b.timer.Stop()
	b.mu.Unlock()
	err := b.body.Close()
	b.cancel()
	return err
}
