package claudesurface

import (
	"context"
	"encoding/base64"
	"errors"
	"fmt"
	"os"
	"strings"

	"github.com/zm2231/agenthail/internal/surface"
)

// EnsureWritable refuses a conversation that more than one config root
// holds, since a send or control could reach either copy. Every write path of
// the adapter checks it itself as well, whoever calls it.
func (c *Claude) EnsureWritable(ctx context.Context, sess *surface.Session) error {
	if sess == nil {
		return nil
	}
	if _, err := c.conversationRoot(ctx, sess.ID); err != nil {
		return err
	}
	return c.ensureOneHolder(sess)
}

// EnsureLiveProcess is EnsureWritable for an answer, interrupt, steer or
// setting, which goes only to the process already holding the session and
// never resumes the conversation. It refuses what the records show, a
// conversation in two config roots or one several processes hold without a
// pin, but does not wait on a record that cannot be read: such an action
// cannot reach a second copy, and the record may be the holder's own,
// mid-rewrite.
func (c *Claude) EnsureLiveProcess(ctx context.Context, sess *surface.Session) error {
	if sess == nil {
		return nil
	}
	read := c.scanRecords(ctx)
	if _, err := read.holdingRoot(sess.ID); err != nil {
		return err
	}
	return checkHolders(sess, read, false)
}

func (c *Claude) Send(ctx context.Context, sess *surface.Session, message string) (*surface.SendResult, error) {
	if err := peerSlashCommand(sess, message); err != nil {
		return nil, err
	}
	if err := c.EnsureWritable(ctx, sess); err != nil {
		return nil, err
	}
	way, err := c.reach(ctx, sess)
	if err != nil {
		return nil, err
	}
	if claudeHosted(sess) {
		return nil, surface.DeliveryUnavailable(fmt.Errorf("%w: Claude conversation %s resumed in the Claude host", surface.ErrRouteChanged, sess.ID))
	}
	if sess.Transport == "uds" {
		if err := peerSlashCommand(sess, message); err != nil {
			return nil, err
		}
		result, err := c.sendPeer(ctx, sess, message)
		return way.notice(result), err
	}
	if _, err := ownTurn(ctx); err != nil {
		return nil, surface.DeliveryUnavailable(fmt.Errorf("%w: %w; %s has no messaging socket yet", surface.ErrDeliveryHeld, surface.ErrNotOwnTurn, sess.ID))
	}
	result, err := c.postWhenIdle(ctx, sess, message, nil)
	return way.notice(result), err
}

// peerSlashCommand rejects a slash command for the peer socket, which cannot
// run one. It is checked before reaching the session and again on the
// transport the session was reached through.
func peerSlashCommand(sess *surface.Session, message string) error {
	if _, command := surface.SlashCommandName(strings.TrimSpace(message)); sess.Transport == "uds" && command {
		return surface.DeliveryTerminal(fmt.Errorf("Claude peer messages cannot execute slash commands; use the Claude session directly"), surface.DeliveryInvalidRequest)
	}
	return nil
}

func (c *Claude) postWhenIdle(ctx context.Context, sess *surface.Session, message string, images surface.Uploads) (*surface.SendResult, error) {
	message = surface.LabelCLI(ctx, message)
	observation, err := c.Observe(ctx, sess)
	if err != nil {
		return nil, err
	}
	if observation.Status != surface.StatusIdle || observation.ActiveTurnID != "" {
		return &surface.SendResult{UUID: sess.ID, Accepted: false}, nil
	}
	content, err := claudeUserContent(message, images)
	if err != nil {
		return nil, err
	}
	return c.postContent(ctx, sess, content)
}

// NativeImages is true only for a person's turn over the web bridge, which
// carries Messages API content blocks. The peer socket carries text.
func (c *Claude) NativeImages(_ *surface.Session, route surface.Route) bool {
	return route == surface.RouteHumanTurn
}

// claudeUserContent is the user message content: plain text, or image
// blocks followed by the text when the turn carries images.
func claudeUserContent(message string, images surface.Uploads) (any, error) {
	if len(images) == 0 {
		return message, nil
	}
	blocks := make([]map[string]any, 0, len(images)+1)
	for _, image := range images {
		data, err := os.ReadFile(image.Path)
		if err != nil {
			return nil, surface.DeliveryTerminal(fmt.Errorf("read attached image %s: %w", image.Name, err), surface.DeliveryInvalidRequest)
		}
		blocks = append(blocks, map[string]any{"type": "image", "source": map[string]any{"type": "base64", "media_type": image.MediaType, "data": base64.StdEncoding.EncodeToString(data)}})
	}
	if message != "" {
		blocks = append(blocks, map[string]any{"type": "text", "text": message})
	}
	return blocks, nil
}

// Route sends a person's message as their own turn through the session host or the
// session's web bridge identity, the routes that record it as the user's turn. A
// session with no live process resumes in the host, so a person's message to it
// is a turn too. Every other message to a session the host runs, or will run
// once it resumes, is a turn in the host's input under its sender's label:
// Claude's cross-session policy holds a peer message to it with no prompt to
// approve one, so it would expire. Other messages to a session with a native
// peer socket take that socket.
func (c *Claude) Route(sess *surface.Session, author surface.Author) surface.Route {
	if author == surface.AuthorPerson && c.canSendHumanTurn(sess) {
		return surface.RouteHumanTurn
	}
	if claudeHosted(sess) || sess != nil && !claudeProcessAlive(sess.PID) {
		return surface.RouteAgenthailTurn
	}
	if sess != nil && sess.Transport == "uds" {
		return surface.RoutePeer
	}
	return surface.RouteSend
}

func (c *Claude) canSendHumanTurn(sess *surface.Session) bool {
	return sess != nil && sess.Surface == surface.KindClaude && (claudeHosted(sess) || !claudeProcessAlive(sess.PID) || !c.remoteControlUnusable(sess))
}

// SendHumanTurn submits a message through Claude's authenticated web bridge as
// a user event, even when the session also has a native peer socket.
func (c *Claude) SendHumanTurn(ctx context.Context, sess *surface.Session, message string, images surface.Uploads) (*surface.SendResult, error) {
	if sess == nil {
		return nil, surface.DeliveryTerminal(errors.New("Claude session is required"), surface.DeliveryInvalidRequest)
	}
	if err := c.EnsureWritable(ctx, sess); err != nil {
		return nil, err
	}
	if !c.canSendHumanTurn(sess) {
		return nil, surface.DeliveryUnavailable(errors.New("Claude web bridge session is unavailable"))
	}
	way, err := c.reach(ctx, sess)
	if err != nil {
		return nil, err
	}
	if claudeHosted(sess) {
		result, err := c.sendHostTurn(ctx, sess, message, "", images, true, true)
		return way.notice(result), err
	}
	if !c.canSendHumanTurn(sess) {
		return nil, surface.DeliveryUnavailable(fmt.Errorf("%w: Claude conversation %s runs without its web bridge", surface.ErrRouteChanged, sess.ID))
	}
	result, err := c.postWhenIdle(ctx, sess, message, images)
	if !errors.Is(err, errRemoteControlGone) {
		return result, err
	}
	sess.Bridge = ""
	if sess.Transport != "uds" {
		return nil, surface.DeliveryTerminal(fmt.Errorf("%w and Claude conversation %s has no messaging socket to take the message", err, sess.ID), surface.DeliveryTargetMissing)
	}
	return nil, surface.DeliveryUnavailable(fmt.Errorf("%w: %w; Claude conversation %s takes it on its messaging socket", surface.ErrRouteChanged, errRemoteControlGone, sess.ID))
}
