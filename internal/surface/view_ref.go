package surface

import (
	"encoding/json"
	"strings"
)

const ViewResultKey = "agenthailView"

type ViewRef struct {
	Name    string `json:"name"`
	Title   string `json:"title"`
	Height  int    `json:"height"`
	Version int    `json:"version"`
}

type ViewResult struct {
	View ViewRef `json:"agenthailView"`
	Then string  `json:"then"`
}

func viewRef(item TimelineItem) *ViewRef {
	if item.Kind != "toolResult" && item.Kind != "tool" {
		return nil
	}
	text := strings.TrimSpace(item.Text)
	if !strings.HasPrefix(text, `{"`+ViewResultKey+`":`) {
		return nil
	}
	var result ViewResult
	if json.Unmarshal([]byte(text), &result) != nil || result.View.Name == "" {
		return nil
	}
	return &result.View
}
