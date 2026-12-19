package agentcard

import (
	"strings"
	"testing"
)

func TestASessionWithAgenthailsToolsAsksThroughAgenthailAndDecidesWithTheirBasis(t *testing.T) {
	direct := askLine(Card{MCP: true, Ask: &Ask{Tool: "AskUserQuestion", Answerable: true, Phone: true}})
	for _, want := range []string{"use agenthail_ask, not your own question tool", "on their phone", "decides: intent", "your scoped item and the views it rests on", "does not wait"} {
		if !strings.Contains(direct, want) {
			t.Fatalf("card line %q lacks %q", direct, want)
		}
	}
	worker := askLine(Card{MCP: true, ReportTo: "@lead"})
	if !strings.Contains(worker, "Questions go to @lead") || !strings.Contains(worker, "goes through agenthail_ask with decides") {
		t.Fatalf("worker line = %q", worker)
	}
	if plain := askLine(Card{Ask: &Ask{Tool: "AskUserQuestion", Answerable: true}}); !strings.Contains(plain, "use AskUserQuestion") {
		t.Fatalf("without Agenthail's tools the session asks with its own: %q", plain)
	}
}
