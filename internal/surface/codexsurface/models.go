package codexsurface

import (
	"context"
	"fmt"

	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/transcript"
)

func (c *Codex) Model(ctx context.Context, sess *surface.Session, name string) (string, error) {
	if name == "" {
		client, err := c.openReader(ctx, sess)
		if err != nil {
			return "", err
		}
		defer client.Close()
		model, err := codexThreadModel(ctx, client, sess.ID)
		return c.bareModel(sess.ID, model), err
	}
	change, err := c.SetModel(ctx, sess, name)
	if err != nil {
		return "", err
	}
	return change.Text(), nil
}

func (c *Codex) SetModel(ctx context.Context, sess *surface.Session, name string) (surface.ModelChange, error) {
	if err := c.SetTurnSetting(ctx, sess, surface.TurnSettingModel, name); err != nil {
		return surface.ModelChange{}, err
	}
	return surface.ModelChange{Model: name}, nil
}

func codexThreadModel(ctx context.Context, client codexClient, threadID string) (string, error) {
	response, err := client.Request(ctx, "thread/read", map[string]any{"threadId": threadID, "includeTurns": false}, codexAppServerWait)
	if err != nil {
		return "", err
	}
	result, _ := response["result"].(map[string]any)
	thread, _ := result["thread"].(map[string]any)
	model := transcript.String(thread, "model")
	if model == "" {
		model = transcript.String(result, "model")
	}
	if model == "" {
		return "", fmt.Errorf("session metadata does not include the active model")
	}
	return model, nil
}

func (c *Codex) Models(ctx context.Context) ([]surface.ModelOption, error) {
	runtimes := c.openRuntimes(ctx)
	defer runtimes.Close()
	clients := runtimes.readers()
	if len(clients) == 0 {
		return nil, runtimes.unavailable()
	}
	return listCodexModels(ctx, clients[0])
}

func listCodexModels(ctx context.Context, conn codexClient) ([]surface.ModelOption, error) {
	var models []surface.ModelOption
	seen := make(map[string]struct{})
	cursor := ""
	for page := 0; page < 20; page++ {
		params := map[string]any{"includeHidden": false, "limit": 100}
		if cursor != "" {
			params["cursor"] = cursor
		}
		response, err := conn.Request(ctx, "model/list", params, codexAppServerWait)
		if err != nil {
			return nil, err
		}
		result, _ := response["result"].(map[string]any)
		data, _ := result["data"].([]any)
		for _, raw := range data {
			value, _ := raw.(map[string]any)
			id := transcript.String(value, "model")
			if id == "" {
				id = transcript.String(value, "id")
			}
			if id == "" {
				continue
			}
			if _, ok := seen[id]; ok {
				continue
			}
			seen[id] = struct{}{}
			displayName := transcript.String(value, "displayName")
			if displayName == "" {
				displayName = id
			}
			models = append(models, surface.ModelOption{
				ID:                        id,
				DisplayName:               displayName,
				Description:               transcript.String(value, "description"),
				Default:                   value["isDefault"] == true,
				SupportedReasoningEfforts: stringList(value["supportedReasoningEfforts"], "reasoningEffort"),
				DefaultReasoningEffort:    transcript.String(value, "defaultReasoningEffort"),
				ServiceTiers:              stringList(value["serviceTiers"], "id"),
			})
		}
		nextCursor, _ := result["nextCursor"].(string)
		if nextCursor == "" || nextCursor == cursor {
			break
		}
		cursor = nextCursor
	}
	return models, nil
}

func stringList(value any, objectKey string) []string {
	items, ok := value.([]any)
	if !ok {
		return nil
	}
	result := make([]string, 0, len(items))
	for _, item := range items {
		switch item := item.(type) {
		case string:
			if item != "" {
				result = append(result, item)
			}
		case map[string]any:
			if item, ok := item[objectKey].(string); ok && item != "" {
				result = append(result, item)
			}
		}
	}
	return result
}
