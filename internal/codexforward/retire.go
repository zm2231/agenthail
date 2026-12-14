package codexforward

import (
	"context"
	"time"
)

// RetireHandForwarder removes the hand-made forwarder once the forward
// serves and no Codex Desktop can depend on the hand-made one: either none
// runs, or the one running is connected through the forward.
func RetireHandForwarder(ctx context.Context, forward *Forward, hand HandForwarder, desktopPID func() int, interval time.Duration, logf func(string, ...any)) {
	ticker := time.NewTicker(interval)
	defer ticker.Stop()
	for {
		if !hand.Present() {
			return
		}
		if serving, _ := forward.Serving(); serving && (forward.Active() > 0 || desktopPID() == 0) {
			if err := hand.Remove(); err != nil {
				logf("codex desktop forward: remove the hand-made forwarder: %s", err)
			} else {
				logf("codex desktop forward: removed the hand-made forwarder")
				return
			}
		}
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
		}
	}
}
