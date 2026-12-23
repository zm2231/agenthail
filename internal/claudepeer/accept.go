package claudepeer

import (
	"net"
	"sync"
	"time"
)

const (
	maxConnections = 8
	stopReadGrace  = 250 * time.Millisecond
)

type connections struct {
	stopGrace time.Duration
	mu        sync.Mutex
	open      map[net.Conn]struct{}
	stopping  bool
	handlers  sync.WaitGroup
}

func (c *connections) accept(ln net.Listener, deadline time.Duration, handle func(net.Conn)) {
	sem := make(chan struct{}, maxConnections)
	for {
		conn, err := ln.Accept()
		if err != nil {
			return
		}
		select {
		case sem <- struct{}{}:
		default:
			conn.Close()
			continue
		}
		c.admit(conn, deadline)
		c.handlers.Go(func() {
			defer func() { <-sem }()
			defer c.release(conn)
			handle(conn)
		})
	}
}

func (c *connections) admit(conn net.Conn, deadline time.Duration) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.open == nil {
		c.open = map[net.Conn]struct{}{}
	}
	c.open[conn] = struct{}{}
	_ = conn.SetDeadline(time.Now().Add(deadline))
	if c.stopping {
		_ = conn.SetReadDeadline(time.Now().Add(c.stopGrace))
	}
}

func (c *connections) release(conn net.Conn) {
	c.mu.Lock()
	defer c.mu.Unlock()
	delete(c.open, conn)
}

// finish lets a message already arriving be taken, and does not wait for a
// connection that sends nothing. The listeners must have stopped accepting.
func (c *connections) finish() {
	c.mu.Lock()
	c.stopping = true
	for conn := range c.open {
		_ = conn.SetReadDeadline(time.Now().Add(c.stopGrace))
	}
	c.mu.Unlock()
	c.handlers.Wait()
}
