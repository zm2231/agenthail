package codexsurface

import (
	"context"
	"errors"
	"fmt"
	"net"
	"os"
	"strings"

	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/transcript"
)

func (c *Codex) Send(ctx context.Context, sess *surface.Session, message string) (*surface.SendResult, error) {
	return c.SendWithOptions(ctx, sess, message, surface.SendOptions{})
}

func (c *Codex) SendWithOptions(ctx context.Context, sess *surface.Session, message string, options surface.SendOptions) (*surface.SendResult, error) {
	if err := options.TurnOptions.Validate(surface.KindCodex); err != nil {
		return nil, surface.DeliveryTerminal(err, surface.DeliveryInvalidRequest)
	}
	if err := refuseCodexComposerCommand(message); err != nil {
		return nil, err
	}
	message = surface.LabelSender(ctx, message)
	release, err := c.home.acquireThreadWrite(ctx, sess.ID)
	if err != nil {
		return nil, surface.DeliveryUnavailable(err)
	}
	defer release()
	conn, err := c.openWriter(ctx, sess)
	if err != nil {
		return nil, err
	}
	defer conn.Close()
	active, err := c.activeTurnID(ctx, conn, sess.ID, "")
	if err != nil {
		return nil, surface.DeliveryUnavailable(fmt.Errorf("inspect active turn: %w", err))
	}
	if active != "" {
		return &surface.SendResult{UUID: sess.ID, Accepted: false}, nil
	}
	c.refreshTools(ctx, conn, sess)
	params := map[string]any{
		"threadId": sess.ID,
		"input":    codexUserInput(message, options.Images),
	}
	setCodexClientMessageID(ctx, params)
	if err := applyCodexTurnOptions(c.routedModel(sess.ID, options.Model), options.TurnOptions, params); err != nil {
		return nil, surface.DeliveryUnavailable(err)
	}
	delivered := c.withTurnContext(ctx, conn, *sess, params)
	resp, err := c.startTurn(ctx, conn, sess.ID, "turn/start", params)
	if err != nil {
		return nil, codexOperationOutcome(fmt.Errorf("turn/start: %w", err))
	}
	delivered()
	turnID := sess.ID
	if result, _ := resp["result"].(map[string]any); result != nil {
		if turn, _ := result["turn"].(map[string]any); turn != nil && transcript.String(turn, "id") != "" {
			turnID = transcript.String(turn, "id")
		} else if value := transcript.String(result, "turnId"); value != "" {
			turnID = value
		}
	}
	return &surface.SendResult{UUID: turnID, Accepted: true}, nil
}

// setCodexClientMessageID tags the turn's user message with the delivery's id, which Codex keeps in the rollout as clientId.
func setCodexClientMessageID(ctx context.Context, params map[string]any) {
	if id := surface.MessageUUID(ctx); id != "" {
		params["clientUserMessageId"] = id
	}
}

// NativeImages is true on every route: each Codex transport speaks the
// app-server protocol, whose turn input takes local image paths.
func (c *Codex) NativeImages(*surface.Session, surface.Route) bool { return true }

// refuseCodexComposerCommand refuses a message that reads as a Codex slash
// command. Codex runs those only in its own composer; turn input passes the
// text to the model as a prompt, so the command never runs. As in that
// composer, text that starts with a space is a prompt.
func refuseCodexComposerCommand(message string) error {
	name, ok := surface.SlashCommandName(message)
	if !ok {
		return nil
	}
	return surface.DeliveryTerminal(fmt.Errorf("Codex runs /%s only in its own composer; sent here it would reach the model as plain text and nothing would run. To use a skill named %s, send $%s", name, name, name), surface.DeliveryInvalidRequest)
}

func codexUserInput(message string, images surface.Uploads) []map[string]any {
	input := make([]map[string]any, 0, 1+len(images))
	if message != "" || len(images) == 0 {
		input = append(input, map[string]any{"type": "text", "text": message})
	}
	for _, image := range images {
		input = append(input, map[string]any{"type": "localImage", "path": image.Path})
	}
	return input
}

func codexDirectInputAccepted(response map[string]any) bool {
	result, _ := response["result"].(map[string]any)
	thread, _ := result["thread"].(map[string]any)
	accepts, _ := thread["canAcceptDirectInput"].(bool)
	return accepts
}

func isCodexTimeout(err error) bool {
	if errors.Is(err, context.DeadlineExceeded) || errors.Is(err, os.ErrDeadlineExceeded) {
		return true
	}
	var netErr net.Error
	if errors.As(err, &netErr) && netErr.Timeout() {
		return true
	}
	return strings.Contains(strings.ToLower(err.Error()), "app-server request timed out")
}
