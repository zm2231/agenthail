package codexsurface

import (
	"context"
	"errors"
	"fmt"
	"strconv"

	"github.com/zm2231/agenthail/internal/surface"
)

const codexCompactLimit = "model_auto_compact_token_limit"

func (c *Codex) CompactSettings(_ context.Context, sess *surface.Session) ([]surface.TurnSetting, error) {
	store := c.codexConfigStore()
	if store == nil {
		return nil, nil
	}
	overrides, err := store.CodexConfigOverrides(sess.ID)
	if err != nil {
		return nil, err
	}
	return []surface.TurnSetting{surface.CompactWindowSetting(codexLimitValue(overrides), surface.TurnSettingAppliesNextLoad, "")}, nil
}

func (c *Codex) SetCompactSetting(ctx context.Context, sess *surface.Session, key, value string) error {
	if key != surface.CompactSettingWindow {
		return fmt.Errorf("%w: a Codex thread offers only its compact window", surface.ErrUnsupported)
	}
	if err := surface.ValidCompactWindow(value); err != nil {
		return err
	}
	store := c.codexConfigStore()
	if store == nil {
		return fmt.Errorf("%w: this Codex has no config store", surface.ErrUnsupported)
	}
	if sess.Status == surface.StatusBusy {
		return errCompactWhileWorking()
	}
	var limit any
	if value != surface.CompactAuto {
		limit, _ = strconv.ParseInt(value, 10, 64)
	}
	release, err := c.home.acquireThreadWrite(ctx, sess.ID)
	if err != nil {
		return surface.DeliveryUnavailable(err)
	}
	defer release()
	client, err := c.openRoute(ctx, sess)
	if err != nil {
		return surface.DeliveryUnavailable(err)
	}
	defer client.Close()
	if err := c.requireDirectInput(ctx, client, sess); err != nil {
		if surface.IsDeliveryTerminal(err) {
			return err
		}
		return surface.DeliveryUnavailable(err)
	}
	previous, err := store.SetCodexConfigOverride(sess.ID, codexCompactLimit, limit)
	if err != nil {
		return err
	}
	return c.reloadThread(ctx, client, sess, func() error { return store.RestoreCodexConfigOverrides(sess.ID, previous) })
}

// A reload Codex refused is undone before any follower resumes with it.
func (c *Codex) reloadThread(ctx context.Context, client codexClient, sess *surface.Session, undo func() error) error {
	if err := c.reloadRefused(ctx, client, sess.ID); err != nil {
		switch {
		case errors.Is(err, errTurnInFlight):
			err = errCompactWhileWorking()
		case errors.Is(err, errGoalActive):
			err = fmt.Errorf("%w: the thread's %v; change its compact window once the goal is paused or complete", surface.ErrInvalidTurnSetting, err)
		}
		if undoErr := undo(); undoErr != nil {
			err = fmt.Errorf("%w; restoring the previous compact window also failed: %v", err, undoErr)
		}
		return err
	}
	release := c.subscriptions.exclusive(sess.ID)
	dropped := c.dropFollowers(ctx, client, sess.ID)
	sent, err := c.resumeAlone(ctx, client, sess)
	var refused *codexRPCError
	switch {
	case err == nil:
	case !sent || errors.As(err, &refused):
		if undoErr := undo(); undoErr != nil {
			err = fmt.Errorf("%w; restoring the previous compact window also failed: %v", err, undoErr)
		}
	default:
		err = fmt.Errorf("%w; Codex may have taken the new compact window, so it stays set and applies the next time Codex loads this thread", err)
	}
	c.restoreFollowers(ctx, dropped, sess.ID)
	release()
	return err
}

// dropFollowers unsubscribes this process's other connections from the
// thread, since Codex rebuilds a thread only once no connection subscribes
// it. Call it under the thread's exclusive gate.
func (c *Codex) dropFollowers(ctx context.Context, client codexClient, threadID string) []codexClient {
	var dropped []codexClient
	for _, follower := range c.subscriptions.clients(threadID) {
		if follower == client {
			continue
		}
		c.subscriptions.remove(threadID, follower)
		if _, err := follower.Request(ctx, "thread/unsubscribe", map[string]any{"threadId": threadID}, codexAppServerWait); err != nil {
			_ = follower.Close()
			continue
		}
		dropped = append(dropped, follower)
	}
	return dropped
}

// restoreFollowers runs under the same gate, so a follower leaving meanwhile leaves after it is restored.
func (c *Codex) restoreFollowers(ctx context.Context, dropped []codexClient, threadID string) {
	for _, follower := range dropped {
		if !c.followLoadedThread(ctx, follower, threadID) {
			_ = follower.Close()
		}
	}
}

var (
	errTurnInFlight = errors.New("a turn is starting or running")
	errGoalActive   = errors.New("its goal is active, and Codex starts the goal's next turn on its own")
)

// reloadRefused says why the thread cannot be reloaded now. A reload aborts
// a turn that starts during it, so the thread must have no turn starting or
// running and no active goal.
func (c *Codex) reloadRefused(ctx context.Context, client codexClient, threadID string) error {
	if busy, err := c.turnInFlight(ctx, client, threadID); err != nil {
		return err
	} else if busy {
		return errTurnInFlight
	}
	if active, err := codexGoalActive(ctx, client, threadID); err != nil {
		return err
	} else if active {
		return errGoalActive
	}
	return nil
}

func errCompactWhileWorking() error {
	return fmt.Errorf("%w: the thread is working; change its compact window once it is idle", surface.ErrInvalidTurnSetting)
}

// Codex joins a loaded thread on a resume that carries no config and rebuilds
// it only on one that does, so the reload always carries one, empty when the
// thread has no overrides left.
func (c *Codex) resumeAlone(ctx context.Context, client codexClient, sess *surface.Session) (sent bool, err error) {
	c.subscriptions.remove(sess.ID, client)
	if _, err := client.Request(ctx, "thread/unsubscribe", map[string]any{"threadId": sess.ID}, codexAppServerWait); err != nil {
		return false, fmt.Errorf("thread/unsubscribe: %w", err)
	}
	if _, err := c.resumeThread(ctx, client, sess, map[string]any{"threadId": sess.ID, "config": map[string]any{}}); err != nil {
		return true, fmt.Errorf("reload the thread with its compact window: %w", err)
	}
	c.subscriptions.add(sess.ID, client)
	return true, nil
}

func codexLimitValue(config map[string]any) string {
	switch limit := config[codexCompactLimit].(type) {
	case float64:
		return strconv.FormatInt(int64(limit), 10)
	case int64:
		return strconv.FormatInt(limit, 10)
	case int:
		return strconv.Itoa(limit)
	}
	return ""
}
