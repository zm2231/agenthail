package codexforward

import (
	"context"
	"fmt"
	"net/http"
	"time"

	"github.com/gorilla/websocket"
)

// Probe completes one websocket upgrade through the forward, which proves
// the forward and the daemon socket behind it both accept Desktop.
func Probe(ctx context.Context, state State) error {
	dialer := websocket.Dialer{HandshakeTimeout: 5 * time.Second}
	conn, response, err := dialer.DialContext(ctx, state.URL(), http.Header{})
	if err != nil {
		if response != nil {
			return fmt.Errorf("the forward on 127.0.0.1:%d answered HTTP %d", state.Port, response.StatusCode)
		}
		return fmt.Errorf("the forward on 127.0.0.1:%d is not answering: %w", state.Port, err)
	}
	return conn.Close()
}
