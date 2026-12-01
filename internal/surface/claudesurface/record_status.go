package claudesurface

import (
	"context"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
)

// applyRecordStatus reports whether the transcript decided the status, which
// then already counts every holder of a shared conversation.
func (c *Claude) applyRecordStatus(ctx context.Context, sess *surface.Session, record map[string]any) bool {
	if ts, ok := record["updatedAt"].(float64); ok && ts > 0 {
		sess.LastActive = time.UnixMilli(int64(ts))
	}
	sess.Status = claudePeerStatus(record)
	sess.WaitingOn = c.prompts.answeredWait(sess.ID, c.recordWaiting(sess))
	sess.BackgroundTasks = nil
	sess.UsageLimit, sess.TurnStop = nil, nil
	sess.Activity = nil
	sess.Plan = nil
	sess.Settings = c.observedSettings(ctx, sess)
	observed := false
	if sess.HasLocal {
		if observation, observeErr := c.Observe(ctx, sess); observeErr == nil && observation.Status != surface.StatusUnknown {
			sess.Status = observation.Status
			sess.WaitingOn = observation.WaitingOn
			sess.BackgroundTasks = observation.BackgroundTasks
			sess.UsageLimit, sess.TurnStop = observation.UsageLimit, observation.TurnStop
			sess.Activity = observation.Activity
			sess.Plan = observation.Plan
			observed = true
		}
	}
	if sess.Activity != nil && sess.Activity.LastProgressAt.After(sess.LastActive) {
		sess.LastActive = sess.Activity.LastProgressAt
	}
	return observed
}

func (c *Claude) observedSettings(ctx context.Context, sess *surface.Session) *surface.ObservedSettings {
	if !claudeHosted(sess) {
		return nil
	}
	listed, ok := c.host.session(ctx, sess.ID, sess.PID)
	if !ok || (listed.Model == "" && listed.Effort == "" && listed.PermissionMode == "") {
		return nil
	}
	return &surface.ObservedSettings{Model: listed.Model, Effort: listed.Effort, Permission: listed.PermissionMode}
}
