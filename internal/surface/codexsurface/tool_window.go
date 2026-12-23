package codexsurface

import (
	"encoding/json"
	"slices"
	"strings"

	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/codemode"
	"github.com/zm2231/agenthail/internal/surface/transcript"
)

// codexRecordItems serves one transcript record in order. The window joins a
// tool call, the actions Codex records while it runs and its output into one
// row, and turns a command that outlived its call into a task notice.
func codexRecordItems(window *surface.CodexToolWindow, record map[string]any, turnID string, secretBefore codexCallSecret) []surface.TimelineItem {
	payload, _ := record["payload"].(map[string]any)
	if codexRecordStartsTurn(record) {
		window.Known = true
		window.Open = nil
		window.Inputs = nil
	}
	if transcript.String(record, "type") == "event_msg" && transcript.String(payload, "type") == "item_completed" {
		item, _ := payload["item"].(map[string]any)
		if transcript.String(item, "type") == "UserMessage" {
			return codexClaimInput(window, item, turnID)
		}
		return codexCompletedItems(window, item, turnID)
	}
	items := codexTimelineItems(record)
	if len(items) == 0 {
		if opaque := codexOpaqueTimelineItem(record); opaque != nil {
			items = []surface.TimelineItem{*opaque}
		}
	}
	codexOpenInput(window, record, items, turnID)
	if _, ended := codexRecordEndsTurn(record); ended {
		window.Open = nil
		return items
	}
	if transcript.String(record, "type") != "response_item" || len(items) == 0 || items[0].CallID == "" {
		return items
	}
	switch transcript.String(payload, "type") {
	case "function_call", "custom_tool_call":
		codexOpenCall(window, record, items[0], turnID)
	case "function_call_output", "custom_tool_call_output":
		codexWithholdAnswer(window, &items[0], secretBefore)
		if index := slices.IndexFunc(window.Open, func(call surface.CodexOpenCall) bool { return call.CallID == items[0].CallID }); index >= 0 {
			return codexCallOutput(window, index, items)
		}
	}
	return items
}

// codexOpenInput holds a message Codex attributes to its user until the
// completion that follows it names the client that sent it.
func codexOpenInput(window *surface.CodexToolWindow, record map[string]any, items []surface.TimelineItem, turnID string) {
	payload, _ := record["payload"].(map[string]any)
	if transcript.String(record, "type") != "response_item" || len(items) == 0 || items[0].Kind != "message" || items[0].Role != "user" || !codexUserProvenance(payload) {
		return
	}
	key := codexTranscriptItemKey(record, items[0], 0)
	if key == "" {
		return
	}
	window.Inputs = append(slices.Clone(window.Inputs), surface.CodexOpenInput{Key: key, TurnID: turnID, At: transcript.String(record, "timestamp"), Text: items[0].Text})
}

// codexForgetInput drops a held message whose record is served as a duplicate
// of the user_message event before it.
func codexForgetInput(window *surface.CodexToolWindow, record map[string]any, items []surface.TimelineItem) {
	if len(items) == 0 || len(window.Inputs) == 0 {
		return
	}
	key := codexTranscriptItemKey(record, items[0], 0)
	window.Inputs = slices.DeleteFunc(slices.Clone(window.Inputs), func(input surface.CodexOpenInput) bool { return input.Key == key })
}

func codexUserProvenance(payload map[string]any) bool {
	metadata, _ := payload["internal_chat_message_metadata_passthrough"].(map[string]any)
	if kinds, _ := metadata["content_item_kinds"].([]any); len(kinds) > 0 {
		return !slices.ContainsFunc(kinds, func(raw any) bool {
			kind, _ := raw.(string)
			return !strings.HasPrefix(kind, "user.")
		})
	}
	entries, _ := metadata["content_item_metadata"].([]any)
	return slices.ContainsFunc(entries, func(raw any) bool {
		entry, _ := raw.(map[string]any)
		provenance, _ := entry["provenance"].(map[string]any)
		return transcript.String(provenance, "type") == "user"
	})
}

// codexClaimInput serves the held message again under its own key, now with
// the client id Codex recorded for it. A message no client sent was typed
// into Codex itself.
func codexClaimInput(window *surface.CodexToolWindow, item map[string]any, turnID string) []surface.TimelineItem {
	text := strings.TrimSpace(codexUserMessageText(item["content"]))
	index := slices.IndexFunc(window.Inputs, func(input surface.CodexOpenInput) bool {
		return input.TurnID == turnID && strings.TrimSpace(input.Text) == text
	})
	if index < 0 {
		return nil
	}
	input := window.Inputs[index]
	window.Inputs = slices.Delete(slices.Clone(window.Inputs), index, index+1)
	row := surface.TimelineItem{ID: input.Key, Kind: "message", Role: "user", Title: "user", Text: input.Text, Timestamp: input.At, MessageID: transcript.String(item, "client_id")}
	if row.MessageID == "" {
		row.Origin = surface.OriginPerson
	}
	return []surface.TimelineItem{row}
}

func codexUserMessageText(content any) string {
	blocks, _ := content.([]any)
	var parts []string
	for _, raw := range blocks {
		block, _ := raw.(map[string]any)
		if transcript.String(block, "type") != "text" {
			continue
		}
		if text := transcript.String(block, "text"); text != "" && !codexImageWrapper(text) {
			parts = append(parts, text)
		}
	}
	return strings.Join(parts, "\n\n")
}

func codexOpenCall(window *surface.CodexToolWindow, record map[string]any, item surface.TimelineItem, turnID string) {
	payload, _ := record["payload"].(map[string]any)
	call := surface.CodexOpenCall{CallID: item.CallID, CallKey: codexTranscriptItemKey(record, item, 0), TurnID: turnID, At: transcript.String(record, "timestamp"), Tools: []string{item.Title}, Secret: codexQuestionSecret(payload)}
	if calls, ok := codexCodeModeScript(payload); ok {
		call.Tools = nil
		for _, script := range calls {
			call.Tools = append(call.Tools, codemode.ToolName(script.Tool))
		}
		call.Commands = codexScriptCommands(calls)
	} else if item.Title == "exec_command" {
		var input map[string]any
		_ = json.Unmarshal([]byte(item.Text), &input)
		if command := strings.TrimSpace(transcript.String(input, "cmd")); command != "" {
			call.Commands = []string{command}
		}
	}
	window.Open = append(slices.DeleteFunc(slices.Clone(window.Open), func(other surface.CodexOpenCall) bool { return other.CallID == call.CallID }), call)
}

// codexActionCall finds the open call an action belongs to: the one running
// its command, else the one calling its tool, else the only one open.
func codexActionCall(window *surface.CodexToolWindow, action codexAction, turnID string) int {
	candidate := func(call surface.CodexOpenCall) bool {
		return call.TurnID == "" || turnID == "" || call.TurnID == turnID
	}
	if action.Command != "" {
		if index := slices.IndexFunc(window.Open, func(call surface.CodexOpenCall) bool {
			return candidate(call) && slices.Contains(call.Commands, action.Command)
		}); index >= 0 {
			return index
		}
		if codexBackgroundIndex(window, action.Command) >= 0 {
			return -1
		}
	}
	if index := slices.IndexFunc(window.Open, func(call surface.CodexOpenCall) bool {
		return candidate(call) && slices.Contains(call.Tools, action.Tool)
	}); index >= 0 {
		return index
	}
	only := -1
	for index, call := range window.Open {
		if candidate(call) {
			if only >= 0 {
				return -1
			}
			only = index
		}
	}
	return only
}

func codexCompletedItems(window *surface.CodexToolWindow, item map[string]any, turnID string) []surface.TimelineItem {
	if transcript.String(item, "type") == "SubAgentActivity" {
		return codexSubAgentActivity(window, item)
	}
	action, ok, mirrored := codexCompletedAction(item)
	if mirrored {
		return nil
	}
	if !ok {
		return []surface.TimelineItem{codexUnknownItem(transcript.String(item, "type"))}
	}
	if index := codexActionCall(window, action, turnID); index >= 0 {
		window.Open = slices.Clone(window.Open)
		call := &window.Open[index]
		call.Commands = slices.DeleteFunc(slices.Clone(call.Commands), func(command string) bool { return command == action.Command })
		call.Failed = call.Failed || action.Failed
		if !call.Consumed {
			call.Consumed = true
			row := surface.TimelineItem{ID: call.CallKey, Kind: "toolCall", Title: action.Tool, Text: codexActionInput(action), CallID: call.CallID, Timestamp: call.At}
			return []surface.TimelineItem{row, codexActionResult(action, call.CallID)}
		}
		return codexActionRow(action, transcript.String(item, "id"))
	}
	if action.Tool == "exec_command" && (window.Known || codexBackgroundIndex(window, action.Command) >= 0) {
		return []surface.TimelineItem{codexBackgroundFinished(window, action)}
	}
	return codexActionRow(action, transcript.String(item, "id"))
}

// Codex records a sub-agent activity beside the collaboration call that shares its id; without that call it is the only record.
func codexSubAgentActivity(window *surface.CodexToolWindow, item map[string]any) []surface.TimelineItem {
	id := transcript.String(item, "id")
	if id != "" && slices.ContainsFunc(window.Open, func(call surface.CodexOpenCall) bool { return call.CallID == id }) {
		return nil
	}
	return []surface.TimelineItem{{Kind: "notice", Title: strings.TrimSpace("Sub-agent " + transcript.String(item, "kind")), Text: transcript.String(item, "agent_path"), CallID: id}}
}

func codexActionRow(action codexAction, id string) []surface.TimelineItem {
	return []surface.TimelineItem{{Kind: "toolCall", Title: action.Tool, Text: codexActionInput(action), CallID: id}, codexActionResult(action, id)}
}

func codexActionInput(action codexAction) string {
	input := map[string]any{}
	for key, value := range action.Input {
		if value != nil && value != "" {
			input[key] = value
		}
	}
	if len(input) == 0 {
		return ""
	}
	encoded, _ := json.Marshal(input)
	return string(encoded)
}

func codexActionResult(action codexAction, callID string) surface.TimelineItem {
	result := surface.TimelineItem{Kind: "toolResult", Title: "Tool result", Text: action.Output, CallID: callID}
	if action.Failed {
		result.Status = "failed"
	}
	return result
}

func codexCallOutput(window *surface.CodexToolWindow, index int, items []surface.TimelineItem) []surface.TimelineItem {
	call := window.Open[index]
	window.Open = slices.Delete(slices.Clone(window.Open), index, index+1)
	output := items[0]
	if call.Consumed {
		if output.Status == "failed" && !call.Failed {
			return []surface.TimelineItem{{Kind: "notice", Title: "Script failed", Text: output.Text, Status: "failed"}}
		}
		return nil
	}
	if len(call.Commands) > 0 && output.Status != "failed" {
		output.Status = codexBackgroundStatus
		background := slices.Clone(window.Background)
		for _, command := range call.Commands {
			background = append(background, surface.CodexBackgroundCommand{CallID: call.CallID, Command: command, At: call.At})
		}
		window.Background = background
	}
	if output.Status == codexBackgroundStatus {
		output.Text = strings.TrimSpace("Running in the background.\n\n" + output.Text)
	}
	return append([]surface.TimelineItem{output}, items[1:]...)
}
