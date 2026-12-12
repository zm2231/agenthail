package codexsurface

import (
	"context"
	"encoding/json"
	"fmt"
	"net"
	"net/http"
	"net/url"
	"os"
	"strings"
	"sync"
	"time"

	"github.com/gorilla/websocket"
	"github.com/zm2231/agenthail/internal/surface"
)

type cdpConn struct {
	ws     *websocket.Conn
	mu     sync.Mutex
	next   int
	target string
}

func (c *Codex) dial(ctx context.Context) (*cdpConn, error) {
	if err := c.DesktopScope(); err != nil {
		return nil, err
	}
	targets, err := surface.ProbeOnce(ctx, codexDesktopProbe{c.desktopURL}, func() ([]codexCDPTarget, error) {
		return resolveCodexRendererEndpoint(ctx, c.desktopURL)
	})
	if err != nil {
		return nil, err
	}
	d := websocket.Dialer{HandshakeTimeout: 5 * time.Second}
	var failures []string
	for _, target := range targets {
		ws, _, dialErr := d.DialContext(ctx, target.wsURL, http.Header{})
		if dialErr != nil {
			failures = append(failures, fmt.Sprintf("%s: %v", target.wsURL, dialErr))
			continue
		}
		conn := &cdpConn{ws: ws, next: 1, target: target.wsURL}
		if probeErr := c.ensureDesktopHook(ctx, conn); probeErr == nil {
			return conn, nil
		} else {
			failures = append(failures, fmt.Sprintf("%s: Desktop app-server bridge unavailable (%v)", target.wsURL, probeErr))
		}
		_ = conn.close()
	}
	return nil, fmt.Errorf("connect Codex Desktop renderer bridge: %s", strings.Join(failures, "; "))
}

func (c *Codex) dialWindow(ctx context.Context, target string) (*cdpConn, error) {
	if err := c.DesktopScope(); err != nil {
		return nil, err
	}
	conn, err := dialCDPTarget(ctx, target)
	if err != nil {
		return nil, fmt.Errorf("connect Codex Desktop renderer bridge: %s: %w", target, err)
	}
	if err := c.ensureDesktopHook(ctx, conn); err != nil {
		_ = conn.close()
		return nil, fmt.Errorf("connect Codex Desktop renderer bridge: %s: Desktop app-server bridge unavailable (%w)", target, err)
	}
	return conn, nil
}

// A failed dial with Desktop's debugging port still open is a Desktop that is starting or busy, not one that quit.
func (c *Codex) desktopListening(ctx context.Context) bool {
	endpoint, err := url.Parse(c.desktopURL)
	if c.DesktopScope() != nil || err != nil || endpoint.Host == "" {
		return false
	}
	conn, err := (&net.Dialer{Timeout: time.Second}).DialContext(ctx, "tcp", endpoint.Host)
	if err != nil {
		return false
	}
	_ = conn.Close()
	return true
}

type codexDesktopProbe struct{ endpoint string }

type codexCDPTarget struct {
	wsURL string
}

func resolveCodexRendererEndpoint(ctx context.Context, endpoint string) ([]codexCDPTarget, error) {
	httpURL := strings.Replace(endpoint, "ws://", "http://", 1)
	httpURL = strings.Replace(httpURL, "wss://", "https://", 1)
	for _, path := range []string{"/json/list", "/json"} {
		req, _ := http.NewRequestWithContext(ctx, "GET", httpURL+path, nil)
		resp, err := localHTTPClient.Do(req)
		if err != nil {
			continue
		}
		var values []map[string]any
		decodeErr := json.NewDecoder(resp.Body).Decode(&values)
		resp.Body.Close()
		if resp.StatusCode != http.StatusOK || decodeErr != nil {
			continue
		}
		var targets []codexCDPTarget
		for _, value := range values {
			if kind, _ := value["type"].(string); kind != "page" {
				continue
			}
			url, _ := value["url"].(string)
			wsURL, _ := value["webSocketDebuggerUrl"].(string)
			// The avatar overlay answers RPC but never receives turn notifications.
			if wsURL == "" || !strings.HasPrefix(url, "app://-/index.html") || strings.Contains(url, "avatar-overlay") {
				continue
			}
			targets = append(targets, codexCDPTarget{wsURL: wsURL})
		}
		if len(targets) > 0 {
			return targets, nil
		}
	}
	return nil, fmt.Errorf("no Codex Desktop renderer debug target at %s; quit Codex and relaunch it with 'agenthail launch codex'", endpoint)
}

func (c *cdpConn) close() error { return c.ws.Close() }

func dialCDPTarget(ctx context.Context, target string) (*cdpConn, error) {
	url := strings.Replace(strings.Replace(target, "http://", "ws://", 1), "https://", "wss://", 1)
	d := websocket.Dialer{HandshakeTimeout: 5 * time.Second}
	ws, _, err := d.DialContext(ctx, url, http.Header{})
	if err != nil {
		return nil, err
	}
	return &cdpConn{ws: ws, next: 1, target: target}, nil
}

// evaluate waits for the result until timeout, or until ctx ends: a
// cancelled caller closes the connection to stop the read at once, since
// Close is the one call that may run alongside a read.
func (c *cdpConn) evaluate(ctx context.Context, expr string, timeout time.Duration) (any, error) {
	result, err := c.command(ctx, "Runtime.evaluate", map[string]any{
		"expression":    expr,
		"awaitPromise":  true,
		"returnByValue": true,
	}, timeout)
	if err != nil {
		return nil, err
	}
	res, _ := result["result"].(map[string]any)
	return res["value"], nil
}

func (c *cdpConn) command(ctx context.Context, method string, params map[string]any, timeout time.Duration) (map[string]any, error) {
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	c.mu.Lock()
	id := c.next
	c.next++
	c.mu.Unlock()

	req := map[string]any{"id": id, "method": method, "params": params}
	c.mu.Lock()
	err := c.ws.WriteJSON(req)
	c.mu.Unlock()
	if err != nil {
		return nil, err
	}

	deadline := time.Now().Add(timeout)
	c.ws.SetReadDeadline(deadline)
	abandoned := make(chan struct{})
	stopAbandon := context.AfterFunc(ctx, func() {
		_ = c.ws.Close()
		close(abandoned)
	})
	defer func() {
		if !stopAbandon() {
			<-abandoned
		}
	}()
	for time.Now().Before(deadline) {
		_, raw, err := c.ws.ReadMessage()
		if err != nil {
			if ctxErr := ctx.Err(); ctxErr != nil {
				return nil, fmt.Errorf("wait for eval response: %w", ctxErr)
			}
			return nil, err
		}
		var msg map[string]any
		if json.Unmarshal(raw, &msg) != nil {
			continue
		}
		msgID, _ := msg["id"].(float64)
		if int(msgID) != id {
			continue
		}
		if failure, _ := msg["error"].(map[string]any); failure != nil {
			text, _ := failure["message"].(string)
			return nil, fmt.Errorf("%s: %s", method, text)
		}
		result, _ := msg["result"].(map[string]any)
		if details, _ := result["exceptionDetails"].(map[string]any); details != nil {
			text, _ := details["text"].(string)
			if exception, _ := details["exception"].(map[string]any); exception != nil {
				if description, _ := exception["description"].(string); description != "" {
					text = description
				}
			}
			return nil, fmt.Errorf("eval error: %s", text)
		}
		res, _ := result["result"].(map[string]any)
		if sub, _ := res["subtype"].(string); sub == "error" {
			desc, _ := res["description"].(string)
			return nil, fmt.Errorf("eval error: %s", desc)
		}
		return result, nil
	}
	return nil, fmt.Errorf("timeout waiting for eval response: %w", os.ErrDeadlineExceeded)
}

var localHTTPClient = &http.Client{Timeout: 5 * time.Second}
