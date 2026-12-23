package codexsurface

import (
	"context"
	"encoding/json"
	"os"
	"slices"
	"strings"

	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/transcript"
)

const codexAnswerNotShown = "Answer not shown"

type codexCallSecret func(callID string) *bool

func codexQuestionSecret(payload map[string]any) *bool {
	secret := false
	if transcript.String(payload, "name") != surface.CodexQuestionTool {
		return &secret
	}
	var arguments struct {
		Questions []struct {
			Secret bool `json:"isSecret"`
		} `json:"questions"`
	}
	if json.Unmarshal([]byte(transcript.String(payload, "arguments")), &arguments) != nil {
		return nil
	}
	for _, question := range arguments.Questions {
		secret = secret || question.Secret
	}
	return &secret
}

func codexSecretBefore(ctx context.Context, file *os.File, offset int64) codexCallSecret {
	return func(callID string) *bool {
		var secret *bool
		call := func(record map[string]any) bool {
			payload, _ := record["payload"].(map[string]any)
			if transcript.String(payload, "call_id") != callID || transcript.String(payload, "name") == "" {
				return false
			}
			secret = codexQuestionSecret(payload)
			return true
		}
		_, _, _ = transcript.RecordBefore(ctx, file, offset, transcript.LineContains([]byte(callID)), call)
		return secret
	}
}

func codexSecretInFile(ctx context.Context, path string, offset int64) codexCallSecret {
	return func(callID string) *bool {
		file, err := os.Open(path)
		if err != nil {
			return nil
		}
		defer file.Close()
		return codexSecretBefore(ctx, file, offset)(callID)
	}
}

// A long output is cut before it gets here, so an answer is known by how it
// starts rather than by parsing it.
func codexHoldsAnswer(text string) bool {
	return strings.HasPrefix(strings.TrimSpace(text), `{"answers":{`)
}

func codexWithholdAnswer(window *surface.CodexToolWindow, item *surface.TimelineItem, secretBefore codexCallSecret) {
	var secret *bool
	if index := slices.IndexFunc(window.Open, func(call surface.CodexOpenCall) bool { return call.CallID == item.CallID }); index >= 0 {
		secret = window.Open[index].Secret
	}
	if secret == nil && !codexHoldsAnswer(item.Text) {
		return
	}
	if secret == nil && secretBefore != nil {
		secret = secretBefore(item.CallID)
	}
	if secret == nil || *secret {
		item.Text = codexAnswerNotShown
	}
}
