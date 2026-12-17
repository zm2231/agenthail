package claudehooks

import "testing"

func TestAskUserQuestionIsRefusedWithTheWayToAskThroughAgenthail(t *testing.T) {
	out := AskOutput("PreToolUse", "AskUserQuestion")
	spec, _ := out["hookSpecificOutput"].(map[string]any)
	if spec["permissionDecision"] != "deny" || spec["permissionDecisionReason"] != AskThroughAgenthail {
		t.Fatalf("output = %v", out)
	}
	for _, other := range [][2]string{{"PreToolUse", "Bash"}, {"PostToolUse", "AskUserQuestion"}} {
		if AskOutput(other[0], other[1]) != nil {
			t.Fatalf("%v is not refused", other)
		}
	}
}
