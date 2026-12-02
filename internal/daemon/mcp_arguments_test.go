package daemon

import (
	"slices"
	"strings"
	"testing"
)

func TestAFieldTheToolDoesNotTakeIsRefusedWithWhatItTakesAndHowToGetCurrentDefinitions(t *testing.T) {
	f := newMCPWriteFixture(t)
	out, refused := callMCP(t, f.child, "agenthail_end_turn", map[string]any{
		"headline":  "Waiting on the PR",
		"waitUntil": "merged",
		"until":     map[string]any{"kind": "pr", "target": "1488", "repository": "zm2231/agenthail"},
	})
	if !refused || out["code"] != "unknown_field" {
		t.Fatalf("end_turn with unknown fields: refused=%v %v", refused, out)
	}
	message, _ := out["message"].(string)
	for _, want := range []string{
		`agenthail_end_turn has no field "waitUntil"; it takes headline, item, next, until, waitingFor, waitingOn.`,
		`agenthail_end_turn until has no field "repository"`,
		"start a new session",
	} {
		if !strings.Contains(message, want) {
			t.Errorf("refusal %q does not say %q", message, want)
		}
	}
	detail, _ := out["detail"].(map[string]any)
	var fields []string
	for _, field := range detail["fields"].([]any) {
		fields = append(fields, field.(string))
	}
	if !slices.Equal(fields, []string{"until.repository", "waitUntil"}) {
		t.Errorf("detail fields = %v", fields)
	}
	if code := refusalCode(t, f.child, "agenthail_end_turn", map[string]any{"headline": "Waiting on the PR", "until": map[string]any{"kind": "pr", "target": "1488"}}); code == "unknown_field" {
		t.Fatal("end_turn with only known fields was refused as unknown_field")
	}
}
