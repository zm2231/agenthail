package codexsurface

import (
	"context"
	"fmt"
	"slices"
	"strings"
	"testing"

	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/surfacetest"
)

const fakeSecretAnswer = "NOT-A-REAL-TOKEN-zq81"

func questionCall(callID string, secret bool) string {
	return fmt.Sprintf(`{"type":"response_item","payload":{"type":"function_call","name":"request_user_input","call_id":%q,"arguments":"{\"questions\":[{\"id\":\"token\",\"question\":\"What is the token?\",\"isSecret\":%t}]}"}}`, callID, secret)
}

func questionOutput(callID, answer string) string {
	return fmt.Sprintf(`{"type":"response_item","payload":{"type":"function_call_output","call_id":%q,"output":"{\"answers\":{\"token\":{\"answers\":[%s]}}}"}}`, callID, `\"`+answer+`\"`)
}

func toolResults(items []surface.TimelineItem) []string {
	var results []string
	for _, item := range items {
		if item.Kind == "toolResult" {
			results = append(results, item.Text)
		}
	}
	return results
}

func TestASecretAnswerInARolloutIsWithheldWhereverTheReadStarts(t *testing.T) {
	started := `{"type":"event_msg","payload":{"type":"task_started","turn_id":"turn-1"}}`
	ended := `{"type":"event_msg","payload":{"type":"task_complete","turn_id":"turn-1"}}`
	ordinary := `{"answers":{"token":{"answers":["` + fakeSecretAnswer + `"]}}}`
	for name, test := range map[string]struct {
		before []string
		output string
		want   string
	}{
		"secret":              {[]string{started, questionCall("call-q", true)}, questionOutput("call-q", fakeSecretAnswer), codexAnswerNotShown},
		"ordinary":            {[]string{started, questionCall("call-q", false)}, questionOutput("call-q", fakeSecretAnswer), ordinary},
		"call after its end":  {[]string{started, questionCall("call-q", true), ended}, questionOutput("call-q", fakeSecretAnswer), codexAnswerNotShown},
		"no call":             {[]string{started}, questionOutput("call-q", fakeSecretAnswer), codexAnswerNotShown},
		"another tool":        {[]string{started, strings.Replace(questionCall("call-q", true), "request_user_input", "lookup", 1)}, questionOutput("call-q", fakeSecretAnswer), ordinary},
		"another answer's id": {[]string{started, questionCall("call-other", true), questionCall("call-q", false)}, questionOutput("call-q", fakeSecretAnswer), ordinary},
	} {
		t.Run(name, func(t *testing.T) {
			before := strings.Join(test.before, "\n") + "\n"
			path := surfacetest.TimelineFixture(t, before+test.output+"\n")
			page, err := surfacetest.ReadTimeline(context.Background(), &Codex{}, path, 0, 0)
			if err != nil {
				t.Fatal(err)
			}
			if got := toolResults(page.Items); !slices.Equal(got, []string{test.want}) {
				t.Errorf("read %q, want %q", got, test.want)
			}
			if got := toolResults(codexStreamedItems(t, path)); !slices.Equal(got, []string{test.want}) {
				t.Errorf("streamed %q, want %q", got, test.want)
			}
			if got := toolResults(codexStreamedFrom(t, path, int64(len(before)))); !slices.Equal(got, []string{test.want}) {
				t.Errorf("streamed from the result on %q, want %q", got, test.want)
			}
		})
	}
}
