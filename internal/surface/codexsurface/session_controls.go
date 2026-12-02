package codexsurface

import (
	"context"
	"fmt"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
)

func (c *Codex) GoalClear(ctx context.Context, sess *surface.Session) error {
	_, err := c.requestSession(ctx, sess, true, "thread/goal/clear", map[string]any{
		"threadId": sess.ID,
	})
	return err
}

func (c *Codex) Compact(ctx context.Context, sess *surface.Session) error {
	_, err := c.requestSessionWith(ctx, sess, true, func(client codexClient) (map[string]any, error) {
		return c.startTurn(ctx, client, sess.ID, "thread/compact/start", map[string]any{"threadId": sess.ID})
	})
	return err
}

func (c *Codex) Interrupt(ctx context.Context, sess *surface.Session) error {
	return c.interruptTurn(ctx, sess, "")
}

func (c *Codex) InterruptTurn(ctx context.Context, sess *surface.Session, expectedTurnID string) error {
	return c.interruptTurn(ctx, sess, expectedTurnID)
}

func (c *Codex) interruptTurn(ctx context.Context, sess *surface.Session, expectedTurnID string) error {
	release, err := c.home.acquireThreadWrite(ctx, sess.ID)
	if err != nil {
		return surface.DeliveryUnavailable(err)
	}
	defer release()
	conn, err := c.openWriter(ctx, sess)
	if err != nil {
		return err
	}
	defer conn.Close()
	return c.interruptActiveTurn(ctx, conn, sess.ID, expectedTurnID)
}

func (c *Codex) interruptActiveTurn(ctx context.Context, conn codexClient, threadID, expectedTurnID string) error {
	turnID, err := c.activeTurnID(ctx, conn, threadID, expectedTurnID)
	if err != nil {
		return surface.DeliveryUnavailable(err)
	}
	if turnID == "" {
		return &surface.NothingToStopError{}
	}
	if expectedTurnID != "" && turnID != expectedTurnID {
		return fmt.Errorf("selected turn changed before interruption; confirm the active turn again")
	}
	_, err = conn.Request(ctx, "turn/interrupt", map[string]any{
		"threadId": threadID,
		"turnId":   turnID,
	}, codexAppServerWait)
	return err
}

func (c *Codex) Steer(ctx context.Context, sess *surface.Session, message string) error {
	_, _, err := c.SteerWithImages(ctx, sess, message, nil)
	return err
}

// SteerWithImages returns the steered turn and the delivery id it tagged the
// input with, which Codex lists as that user message's clientId.
func (c *Codex) SteerWithImages(ctx context.Context, sess *surface.Session, message string, images surface.Uploads) (string, string, error) {
	if err := refuseCodexComposerCommand(message); err != nil {
		return "", "", err
	}
	message = surface.LabelSender(ctx, message)
	release, err := c.home.acquireThreadWrite(ctx, sess.ID)
	if err != nil {
		return "", "", surface.DeliveryUnavailable(err)
	}
	defer release()
	conn, err := c.openWriter(ctx, sess)
	if err != nil {
		return "", "", err
	}
	defer conn.Close()
	turnID, err := c.activeTurnID(ctx, conn, sess.ID, "")
	if err != nil {
		return "", "", surface.DeliveryUnavailable(err)
	}
	if turnID == "" {
		return "", "", surface.DeliveryUnavailable(fmt.Errorf("%w (use 'send' instead)", surface.ErrNothingToSteer))
	}
	params := map[string]any{
		"threadId":       sess.ID,
		"expectedTurnId": turnID,
		"input":          codexUserInput(message, images),
	}
	setCodexClientMessageID(ctx, params)
	delivered := c.withTurnContext(ctx, conn, *sess, params)
	if _, err := conn.Request(ctx, "turn/steer", params, codexAppServerWait); err != nil {
		return "", "", codexOperationOutcome(fmt.Errorf("turn/steer: %w", err))
	}
	delivered()
	return turnID, surface.MessageUUID(ctx), nil
}

// StopRun ends a thread's run in Codex's app-server daemon, which is shared,
// by interrupting its turn and ending its background terminals rather than
// stopping the process. An interrupt leaves the terminals running until Codex
// unloads the thread. A loaded thread with neither runs nothing, so stopping it
// reports nothing stopped. Either way, dropping Agenthail's subscriptions lets
// Codex unload the idle thread; a viewer that follows it again keeps it loaded
// but runs nothing. A thread the Codex app has loaded is the app's.
func (c *Codex) StopRun(ctx context.Context, sess *surface.Session) (surface.RunStop, error) {
	release, err := c.home.acquireThreadWrite(ctx, sess.ID)
	if err != nil {
		return surface.RunStop{}, surface.DeliveryUnavailable(err)
	}
	defer release()
	runtimes := c.openRuntimes(ctx)
	if err := runtimes.ownershipUnknown(); err != nil {
		runtimes.Close()
		return surface.RunStop{}, surface.DeliveryUnavailable(err)
	}
	switch {
	case runtimes.desktopLoaded[sess.ID]:
		runtimes.Close()
		return surface.RunStop{NotStopped: "it runs in the Codex app"}, nil
	case !runtimes.managedLoaded[sess.ID]:
		runtimes.Close()
		return surface.RunStop{}, nil
	}
	client := runtimes.managed
	runtimes.release(client)
	defer client.Close()
	turnID, err := c.activeTurnID(ctx, client, sess.ID, "")
	if err != nil {
		return surface.RunStop{}, surface.DeliveryUnavailable(err)
	}
	if turnID != "" {
		if _, err := client.Request(ctx, "turn/interrupt", map[string]any{"threadId": sess.ID, "turnId": turnID}, codexAppServerWait); err != nil {
			return surface.RunStop{}, fmt.Errorf("turn/interrupt: %w", err)
		}
	}
	run, err := endBackgroundTerminals(ctx, client, sess.ID)
	if err != nil {
		return surface.RunStop{}, err
	}
	run.Stopped = run.Stopped || turnID != ""
	unlock := c.subscriptions.exclusive(sess.ID)
	defer unlock()
	for _, follower := range c.subscriptions.clients(sess.ID) {
		c.subscriptions.remove(sess.ID, follower)
		if _, err := follower.Request(ctx, "thread/unsubscribe", map[string]any{"threadId": sess.ID}, codexAppServerWait); err != nil {
			_ = follower.Close()
		}
	}
	if _, err := client.Request(ctx, "thread/unsubscribe", map[string]any{"threadId": sess.ID}, codexAppServerWait); err != nil {
		return surface.RunStop{}, fmt.Errorf("thread/unsubscribe: %w", err)
	}
	return run, nil
}

// The daemon gives a stop surfaceOperationTimeout, so terminals still listed
// after this wait are reported rather than failing the archive.
var (
	codexTerminalsCleanWait = 5 * time.Second
	codexTerminalsCleanPoll = 100 * time.Millisecond
)

// Codex queues the clean behind the thread's earlier operations, such as the
// interrupt, and answers before it runs, so the terminals are gone only once
// a listing leaves them out. An app-server without the experimental methods
// lists nothing to end.
func endBackgroundTerminals(ctx context.Context, client codexClient, threadID string) (surface.RunStop, error) {
	terminals, err := listCodexTerminals(ctx, client, threadID)
	switch {
	case codexTerminalsUnavailable(err) || codexTerminalsThreadGone(err):
		return surface.RunStop{}, nil
	case err != nil:
		return surface.RunStop{}, fmt.Errorf("%s: %w", codexTerminalsMethod, err)
	case len(terminals) == 0:
		return surface.RunStop{}, nil
	}
	if _, err := client.Request(ctx, codexTerminalsCleanMethod, map[string]any{"threadId": threadID}, codexAppServerWait); err != nil {
		return surface.RunStop{}, fmt.Errorf("%s: %w", codexTerminalsCleanMethod, err)
	}
	deadline := time.Now().Add(codexTerminalsCleanWait)
	for {
		terminals, err = listCodexTerminals(ctx, client, threadID)
		if codexTerminalsThreadGone(err) || (err == nil && len(terminals) == 0) {
			return surface.RunStop{Stopped: true}, nil
		}
		if err != nil {
			return surface.RunStop{}, fmt.Errorf("%s: %w", codexTerminalsMethod, err)
		}
		if time.Now().After(deadline) {
			return surface.RunStop{NotStopped: fmt.Sprintf("Codex still runs %d of its background terminals", len(terminals))}, nil
		}
		select {
		case <-ctx.Done():
			return surface.RunStop{}, ctx.Err()
		case <-time.After(codexTerminalsCleanPoll):
		}
	}
}
