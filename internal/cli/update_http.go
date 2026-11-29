package cli

import (
	"context"
	"fmt"
	"io"
	"net/http"
	"sync/atomic"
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
	body.timer = time.AfterFunc(body.idle, body.stall)
	response.Body = body
	return response, nil
}

type idleBody struct {
	body    io.ReadCloser
	idle    time.Duration
	timer   *time.Timer
	cancel  context.CancelFunc
	stalled atomic.Bool
}

func (b *idleBody) stall() {
	b.stalled.Store(true)
	b.cancel()
}

func (b *idleBody) Read(p []byte) (int, error) {
	n, err := b.body.Read(p)
	if b.stalled.Load() {
		return n, fmt.Errorf("no data received for %s", b.idle)
	}
	if n > 0 {
		b.timer.Reset(b.idle)
	}
	return n, err
}

func (b *idleBody) Close() error {
	b.timer.Stop()
	err := b.body.Close()
	b.cancel()
	return err
}
