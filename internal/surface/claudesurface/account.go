package claudesurface

import (
	"context"
	"errors"
	"fmt"

	"github.com/zm2231/agenthail/internal/claudehost"
	"github.com/zm2231/agenthail/internal/surface"
)

// SwitchAccount applies a prefix to the conversation the host holds now; one
// it does not hold takes the prefix from ModelPrefix when it next opens. A
// conversation a terminal runs keeps the model its own process chose.
func (c *Claude) SwitchAccount(ctx context.Context, sess *surface.Session, _, prefix string) error {
	if !claudeHosted(sess) {
		return fmt.Errorf("%w: Claude session %s runs in a terminal, which picks its own model; it takes the account once Agenthail's Claude host runs it", surface.ErrUnsupported, sess.ID)
	}
	_, err := c.host.client.SetModelPrefix(ctx, sess.ID, prefix)
	c.host.forget()
	switch {
	case claudehost.IsCode(err, "not_open"), errors.Is(err, claudehost.ErrNotRunning):
		return nil
	case err != nil:
		return claudeHostDeliveryError(err)
	}
	return nil
}
