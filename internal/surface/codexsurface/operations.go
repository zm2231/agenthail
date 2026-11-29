package codexsurface

import (
	"context"
	"fmt"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/transcript"
)

func applyCodexTurnOptions(model string, options surface.TurnOptions, params map[string]any) error {
	if err := options.Validate(surface.KindCodex); err != nil {
		return err
	}
	if model != "" {
		params["model"] = model
	}
	if options.ServiceTier != "" {
		params["serviceTierForTurn"] = options.ServiceTier
	}
	if len(options.OutputSchema) > 0 {
		params["outputSchema"] = options.OutputSchema
	}
	return nil
}

func applyCodexLaunchSettings(ctx context.Context, client codexClient, session *surface.Session, model string, options surface.LaunchSettings, params map[string]any) error {
	if err := options.ValidateCodex(); err != nil {
		return err
	}
	if options.Effort != "" {
		params["effort"] = options.Effort
	}
	if options.Mode != "" {
		if model == "" {
			response, err := client.Request(ctx, "thread/read", map[string]any{"threadId": session.ID, "includeTurns": false}, codexAppServerWait)
			if err != nil {
				return err
			}
			result, _ := response["result"].(map[string]any)
			model = transcript.String(result, "model")
			if model == "" {
				thread, _ := result["thread"].(map[string]any)
				model = transcript.String(thread, "model")
			}
			if model == "" {
				return fmt.Errorf("cannot select collaboration mode without the session model")
			}
		}
		var effort any
		if options.Effort != "" {
			effort = options.Effort
		}
		params["collaborationMode"] = map[string]any{"mode": options.Mode, "settings": map[string]any{"model": model, "reasoning_effort": effort, "developer_instructions": nil}}
	}
	return nil
}

func (c *Codex) ForkSession(ctx context.Context, session *surface.Session, options surface.ForkOptions) (*surface.Session, error) {
	params := map[string]any{"threadId": session.ID, "deferGoalContinuation": true, "excludeTurns": true, "threadSource": "agenthail"}
	for k, v := range map[string]string{"model": options.Model, "lastTurnId": options.LastTurnID} {
		if v != "" {
			params[k] = v
		}
	}
	response, err := c.requestSessionWith(ctx, session, true, func(client codexClient) (map[string]any, error) {
		return c.codexThreadRequest(ctx, client, codexThreadFork, session, params)
	})
	if err != nil {
		return nil, codexOperationOutcome(err)
	}
	result, _ := response["result"].(map[string]any)
	thread, _ := result["thread"].(map[string]any)
	id := transcript.String(thread, "id")
	if id == "" {
		return nil, surface.DeliveryOutcomeUnknown(fmt.Errorf("fork returned no thread id"))
	}
	fork := *session
	fork.ID = id
	fork.PID = 0
	fork.Transcript = ""
	fork.Status = surface.StatusIdle
	fork.Name = transcript.String(thread, "name")
	fork.Subagent = codexSubagent(thread)
	fork.ForkedFrom = session.ID
	fork.Cwd = transcript.String(result, "cwd")
	if source := codexSource(thread["source"]); source != "" {
		fork.Source = source
	}
	if fork.Cwd == "" {
		fork.Cwd = transcript.String(thread, "cwd")
	}
	fork.LastActive = time.Now()
	if fork.Cwd == "" {
		fork.Cwd = session.Cwd
	}
	return &fork, nil
}

func nativeQueueParams(session *surface.Session, request surface.NativeQueueRequest) (string, map[string]any, error) {
	params := map[string]any{"threadId": session.ID}
	switch request.Action {
	case "list":
		if request.Cursor != "" {
			params["cursor"] = request.Cursor
		}
		params["limit"] = 100
	case "add", "update":
		if strings.TrimSpace(request.Message) == "" {
			return "", nil, fmt.Errorf("message is required")
		}
		params["input"] = []map[string]any{{"type": "text", "text": request.Message}}
		if request.Action == "add" {
			if request.ClientID == "" {
				return "", nil, fmt.Errorf("clientUserMessageId is required for retry-safe native enqueue")
			}
			params["clientUserMessageId"] = request.ClientID
		} else {
			if request.ID == "" {
				return "", nil, fmt.Errorf("queuedSubmissionId is required")
			}
			params["queuedSubmissionId"] = request.ID
		}
	case "delete":
		if request.ID == "" {
			return "", nil, fmt.Errorf("queuedSubmissionId is required")
		}
		params["queuedSubmissionId"] = request.ID
	case "reorder":
		if len(request.IDs) == 0 {
			return "", nil, fmt.Errorf("queuedSubmissionIds are required")
		}
		params["queuedSubmissionIds"] = request.IDs
	case "start":
		if request.ID != "" {
			params["queuedSubmissionId"] = request.ID
		}
	default:
		return "", nil, fmt.Errorf("native queue action must be list, add, update, delete, reorder, or start")
	}
	return "thread/queue/" + request.Action, params, nil
}

func (c *Codex) NativeQueue(ctx context.Context, session *surface.Session, request surface.NativeQueueRequest) (map[string]any, error) {
	method, params, err := nativeQueueParams(session, request)
	if err != nil {
		return nil, err
	}
	response, err := c.requestSession(ctx, session, request.Action != "list", method, params)
	if err != nil {
		if request.Action != "list" {
			return nil, codexOperationOutcome(err)
		}
		return nil, err
	}
	result, ok := response["result"].(map[string]any)
	if !ok {
		return nil, surface.DeliveryOutcomeUnknown(fmt.Errorf("native queue returned malformed result"))
	}
	return result, nil
}
