package surface

import (
	"encoding/json"
	"path/filepath"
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

const visualizePrefix = "visualize{"

type Visualize struct {
	Path  string `json:"path"`
	Title string `json:"title,omitempty"`
	Mode  string `json:"mode,omitempty"`
}

func VisualizeDirectives(item TimelineItem) ([]Visualize, string) {
	if (item.Kind != "message" && item.Kind != "text") || item.Role != "assistant" || item.Truncated || !strings.Contains(item.Text, visualizePrefix) {
		return nil, ""
	}
	var found []Visualize
	var kept []string
	fenced := false
	for _, line := range strings.Split(item.Text, "\n") {
		trimmed := strings.TrimSpace(line)
		if strings.HasPrefix(trimmed, "```") || strings.HasPrefix(trimmed, "~~~") {
			fenced = !fenced
		}
		if !fenced && strings.HasPrefix(trimmed, visualizePrefix) && strings.HasSuffix(trimmed, "}") {
			var directive Visualize
			if json.Unmarshal([]byte(trimmed[len(visualizePrefix)-1:]), &directive) == nil && filepath.IsAbs(directive.Path) {
				found = append(found, directive)
				continue
			}
		}
		kept = append(kept, line)
	}
	if len(found) == 0 {
		return nil, ""
	}
	text := strings.Join(kept, "\n")
	for strings.Contains(text, "\n\n\n") {
		text = strings.ReplaceAll(text, "\n\n\n", "\n\n")
	}
	return found, strings.TrimSpace(text)
}
