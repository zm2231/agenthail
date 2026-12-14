package codexsurface

import (
	"cmp"
	"context"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/transcript"
)

// StartSession creates the thread on Codex Desktop when its bridge is
// reachable and on Codex's app-server daemon otherwise.
func (c *Codex) StartSession(ctx context.Context, options surface.SessionStartOptions) (*surface.Session, *surface.SendResult, error) {
	lock, err := c.home.acquireWriteLock(ctx)
	if err != nil {
		return nil, nil, surface.DeliveryUnavailable(err)
	}
	defer releaseCodexWriteLock(lock)
	if client, desktopErr := c.openDesktop(ctx); desktopErr == nil {
		defer client.Close()
		if managed, err := c.dialManaged(ctx); err == nil {
			defer managed.Close()
			if c.desktopShared(ctx, client, managed) {
				return c.startSessionOnTransport(ctx, managed, options, codexTransportManaged)
			}
		}
		return c.startSessionOnTransport(ctx, client, options, codexTransportDesktop)
	} else if client, managedErr := c.openManaged(ctx); managedErr == nil {
		defer client.Close()
		return c.startSessionOnTransport(ctx, client, options, codexTransportManaged)
	} else {
		return nil, nil, surface.DeliveryUnavailable(fmt.Errorf("no Codex runtime can create the conversation: %v; %v", desktopErr, managedErr))
	}
}

// PrepareManagedTerminalSession creates the provider-owned thread that the
// interactive terminal will resume. It does not start a model turn.
func (c *Codex) PrepareManagedTerminalSession(ctx context.Context, cwd, model string) (*surface.Session, error) {
	if !c.managed {
		return nil, errors.New("managed Codex terminal preparation requires the managed runtime")
	}
	client, err := c.openManaged(ctx)
	if err != nil {
		return nil, err
	}
	defer client.Close()
	return c.prepareManagedTerminalSession(ctx, client, cwd, model)
}

func (c *Codex) prepareManagedTerminalSession(ctx context.Context, client codexClient, cwd, model string) (*surface.Session, error) {
	params := map[string]any{"threadSource": "agenthail-terminal", "serviceName": "agenthail"}
	if cwd != "" {
		params["cwd"] = cwd
	}
	if model != "" {
		params["model"] = model
	}
	response, err := c.codexThreadRequest(ctx, client, codexThreadStart, nil, params)
	if err != nil {
		return nil, fmt.Errorf("thread/start managed terminal: %w", err)
	}
	result, _ := response["result"].(map[string]any)
	thread, _ := result["thread"].(map[string]any)
	threadID := transcript.String(thread, "id")
	if threadID == "" {
		return nil, errors.New("thread/start managed terminal returned no thread id")
	}
	session := codexSession(thread)
	session.ID = threadID
	session.Surface = surface.KindCodex
	setCodexTransport(&session, codexTransportManaged)
	session.Source = "agenthail"
	if session.Cwd == "" {
		session.Cwd = transcript.String(result, "cwd")
	}
	if session.Cwd == "" {
		session.Cwd = cwd
	}
	return &session, nil
}

func (c *Codex) startSessionOnTransport(ctx context.Context, client codexClient, options surface.SessionStartOptions, transport string) (*surface.Session, *surface.SendResult, error) {
	if err := options.TurnOptions.Validate(surface.KindCodex); err != nil {
		return nil, nil, err
	}
	if err := options.LaunchSettings.ValidateCodex(); err != nil {
		return nil, nil, err
	}
	if options.Agent != "" || options.PermissionMode != "" || options.Name != "" || options.ConfigRoot != "" {
		return nil, nil, fmt.Errorf("name, agent, permission-mode and config root creation options require Claude")
	}
	message := strings.TrimSpace(options.Message)
	if message == "" {
		return nil, nil, fmt.Errorf("message is required")
	}
	if err := refuseCodexComposerCommand(options.Message); err != nil {
		return nil, nil, err
	}
	params := map[string]any{"threadSource": "agenthail", "serviceName": "agenthail"}
	if options.Cwd != "" {
		params["cwd"] = options.Cwd
	}
	if options.Model != "" {
		params["model"] = options.Model
	}
	if options.ApprovalPolicy != "" {
		params["approvalPolicy"] = options.ApprovalPolicy
	}
	response, err := c.codexThreadRequest(ctx, client, codexThreadStart, nil, params)
	if err != nil {
		return nil, nil, fmt.Errorf("thread/start: %w", err)
	}
	result, _ := response["result"].(map[string]any)
	thread, _ := result["thread"].(map[string]any)
	threadID := transcript.String(thread, "id")
	if threadID == "" {
		return nil, nil, fmt.Errorf("thread/start returned no thread id")
	}
	model := options.Model
	if prefix := c.StartModelPrefix(options); prefix != "" {
		model = cmp.Or(model, transcript.String(thread, "model"), transcript.String(result, "model"))
		if model == "" {
			return nil, nil, fmt.Errorf("thread/start named no model to send through the account with prefix %s", prefix)
		}
		model = prefix + "/" + model
	}
	session := &surface.Session{
		ID:         threadID,
		Surface:    surface.KindCodex,
		Name:       surface.DeriveName(transcript.String(thread, "name"), message, 80),
		Cwd:        transcript.String(result, "cwd"),
		Status:     surface.StatusBusy,
		HasLocal:   true,
		Source:     "agenthail",
		LastActive: time.Now(),
	}
	setCodexTransport(session, transport)
	if session.Cwd == "" {
		session.Cwd = options.Cwd
	}
	if err := surface.SessionReady(ctx, *session); err != nil {
		return session, nil, fmt.Errorf("record the new thread before its first turn: %w", err)
	}
	turnParams := map[string]any{
		"threadId": threadID,
		"input":    []map[string]any{{"type": "text", "text": message}},
	}
	setCodexClientMessageID(ctx, turnParams)
	if err := applyCodexTurnOptions(model, options.TurnOptions, turnParams); err != nil {
		return session, nil, err
	}
	if err := applyCodexLaunchSettings(ctx, client, session, model, options.LaunchSettings, turnParams); err != nil {
		return session, nil, err
	}
	delivered := c.withTurnContext(ctx, client, *session, turnParams)
	turnResponse, err := c.startTurn(ctx, client, threadID, "turn/start", turnParams)
	if err != nil {
		return session, nil, codexOperationOutcome(fmt.Errorf("turn/start: %w", err))
	}
	delivered()
	turnID := threadID
	if turnResult, _ := turnResponse["result"].(map[string]any); turnResult != nil {
		if turn, _ := turnResult["turn"].(map[string]any); transcript.String(turn, "id") != "" {
			turnID = transcript.String(turn, "id")
		} else if value := transcript.String(turnResult, "turnId"); value != "" {
			turnID = value
		}
	}
	return session, &surface.SendResult{UUID: turnID, Accepted: true}, nil
}
