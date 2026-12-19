package codexsurface

import (
	"context"
	"fmt"
	"slices"
	"testing"
)

func TestObservingACompletedTurnListsASteerOnALaterItemsPage(t *testing.T) {
	user := func(clientID string) any {
		return map[string]any{"type": "userMessage", "clientId": clientID, "content": []any{map[string]any{"type": "text", "text": clientID}}}
	}
	pages := [][]any{{user("delivery-sent")}, {user("delivery-steer"), map[string]any{"type": "agentMessage", "text": "done"}}}
	for index := 0; index < 120; index++ {
		pages[0] = append(pages[0], map[string]any{"type": "commandExecution", "id": fmt.Sprintf("command-%d", index)})
	}
	itemPages := 0
	startManagedCodex(t, func(method string, params map[string]any) map[string]any {
		switch method {
		case "thread/read":
			return map[string]any{"thread": map[string]any{"id": "thread", "status": map[string]any{"type": "idle"}}}
		case "thread/turns/list":
			summary := []any{user("delivery-sent"), map[string]any{"type": "agentMessage", "text": "done"}}
			return map[string]any{"data": []any{map[string]any{"id": "turn-sent", "status": map[string]any{"type": "completed"}, "itemsView": "summary", "items": summary}}}
		case "thread/items/list":
			if params["turnId"] != "turn-sent" {
				return map[string]any{"data": []any{}}
			}
			itemPages++
			page, next := pages[0], "page-2"
			if params["cursor"] == "page-2" {
				page, next = pages[1], ""
			}
			data := make([]any, len(page))
			for index, item := range page {
				data[index] = map[string]any{"item": item}
			}
			return map[string]any{"data": data, "nextCursor": next}
		}
		return nil
	})
	codex := isolatedManagedRuntime(t)
	for read := 0; read < 2; read++ {
		observation, err := codex.Observe(context.Background(), managedSession())
		if err != nil {
			t.Fatal(err)
		}
		if observation.CompletedTurnID != "turn-sent" || !slices.Equal(observation.InputTurnIDs, []string{"turn-sent", "delivery-steer"}) {
			t.Fatalf("read %d: inputs %q of %q, want the turn and the steer on the second page", read, observation.InputTurnIDs, observation.CompletedTurnID)
		}
	}
	if itemPages != 2 {
		t.Fatalf("read %d item pages over two observations, want the turn's two pages read once", itemPages)
	}
}
