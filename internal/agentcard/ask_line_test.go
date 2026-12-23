package agentcard

import (
	"strings"
	"testing"
)

func TestASessionIsToldToAskThroughTheToolItHas(t *testing.T) {
	ask := &Ask{Tool: "AskUserQuestion", Answerable: true, Phone: true}
	if line := askLine(Card{MCP: true, Ask: ask}); !strings.Contains(line, "agenthail_ask") || strings.Contains(line, "AskUserQuestion") {
		t.Fatalf("with Agenthail's tools: %q", line)
	}
	if line := askLine(Card{Ask: ask}); !strings.Contains(line, "AskUserQuestion") || strings.Contains(line, "agenthail_ask") {
		t.Fatalf("without Agenthail's tools: %q", line)
	}
}
