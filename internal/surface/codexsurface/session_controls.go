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

// StopRun ends a thread's run in whichever app-server has it loaded, Codex
// Desktop's or Codex's shared daemon, without stopping either process. It
// pauses an active goal first: Codex starts the goal's next turn whenever a
// client loads or resumes the thread, so an interrupt alone would not hold.
// It then interrupts the running turn and ends the thread's background
// terminals, which an interrupt leaves running. Codex has no way to close a
// thread, so it stays loaded. In the daemon, Agenthail's subscriptions are
// dropped; in Desktop, the app's own view of the thread is left in place. A
// thread neither has loaded runs nothing, but its goal is still paused.
// Last it ends what the thread's commands detached on this machine, which
// neither the interrupt nor Codex's own exit reaches.
func (c *Codex) StopRun(ctx context.Context, sess *surface.Session) (surface.RunStop, error) {
	run, err := c.stopThreadRun(ctx, sess)
	if err != nil {
		return run, err
	}
	run.Leftovers = localProcesses().endLeftovers(ctx, sess.ID, sess.Cwd)
	if run.Leftovers != nil && run.Leftovers.Ended > 0 {
		run.Stopped = true
	}
	return run, nil
}

func (c *Codex) stopThreadRun(ctx context.Context, sess *surface.Session) (surface.RunStop, error) {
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
	desktop, managed := runtimes.desktopLoaded[sess.ID], runtimes.managedLoaded[sess.ID]
	var client codexClient
	switch {
	case desktop:
		client = runtimes.desktop
	case managed:
		client = runtimes.managed
	default:
		client = runtimes.reader(sess.ID)
	}
	if client == nil {
		runtimes.Close()
		return surface.RunStop{}, nil
	}
	runtimes.release(client)
	defer client.Close()
	paused, err := pauseActiveGoal(ctx, client, sess.ID)
	if err != nil {
		return surface.RunStop{}, err
	}
	if !desktop && !managed {
		return surface.RunStop{GoalPaused: paused}, nil
	}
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
	run.GoalPaused = paused
	if desktop {
		return run, nil
	}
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

// pauseActiveGoal pauses the thread's goal when it is active and reports
// whether it did. An app-server without goals has none to pause.
func pauseActiveGoal(ctx context.Context, client codexClient, threadID string) (bool, error) {
	active, err := codexGoalActive(ctx, client, threadID)
	if codexMethodUnavailable(err) || codexTerminalsThreadGone(err) {
		return false, nil
	}
	if err != nil || !active {
		return false, err
	}
	if _, err := client.Request(ctx, "thread/goal/set", map[string]any{"threadId": threadID, "status": surface.GoalStatusPaused}, codexAppServerWait); err != nil {
		return false, fmt.Errorf("thread/goal/set: %w", err)
	}
	return true, nil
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
	case codexMethodUnavailable(err) || codexTerminalsThreadGone(err):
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
