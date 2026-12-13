package codexsurface

import (
	"context"
	"strings"

	"github.com/zm2231/agenthail/internal/surface"
)

// A Codex model name may hold a slash of its own, so only the session's own
// prefix is ever added or taken off.
func (c *Codex) routedModel(sessionID, model string) string {
	prefix := c.ModelPrefix(sessionID, "")
	if prefix == "" || model == "" || strings.HasPrefix(model, prefix+"/") {
		return model
	}
	return prefix + "/" + model
}

func (c *Codex) bareModel(sessionID, model string) string {
	if prefix := c.ModelPrefix(sessionID, ""); prefix != "" {
		return strings.TrimPrefix(model, prefix+"/")
	}
	return model
}

// SwitchAccount sets the thread's model again under the session's prefix
// now, which ModelPrefix already answers; from is the prefix its model
// carries until then.
func (c *Codex) SwitchAccount(ctx context.Context, sess *surface.Session, from, _ string) error {
	client, err := c.openReader(ctx, sess)
	if err != nil {
		return surface.DeliveryUnavailable(err)
	}
	current, err := codexThreadModel(ctx, client, sess.ID)
	client.Close()
	if err != nil {
		return surface.DeliveryUnavailable(err)
	}
	if from != "" {
		current = strings.TrimPrefix(current, from+"/")
	}
	return c.SetTurnSetting(ctx, sess, surface.TurnSettingModel, current)
}
