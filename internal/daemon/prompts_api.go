package daemon

import (
	"fmt"
	"net/http"
	"strconv"
	"strings"
	"unicode/utf8"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/claudesurface"
)

const (
	promptsDefaultLimit = 50
	promptsMaxLimit     = 200
	promptsMaxQuery     = 200
	promptsScanBatch    = 200
	promptsScanRows     = 2000
	promptsMaxBodyBytes = 64 << 10
)

type promptItem struct {
	SessionID string `json:"sessionId"`
	ItemID    string `json:"itemId"`
	TurnID    string `json:"turnId,omitempty"`
	TS        string `json:"ts"`
	Text      string `json:"text"`
	Sender    string `json:"sender,omitempty"`
}

// promptsHandler answers GET /api/v1/prompts: what a person typed into this
// host's sessions, newest first, for composer history and prompt search.
// Sessions the journal has not recorded contribute nothing.
func (d *Daemon) promptsHandler(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet {
		writeAPIError(w, http.StatusMethodNotAllowed, "method_not_allowed", "method not allowed")
		return
	}
	query := r.URL.Query()
	limit := promptsDefaultLimit
	if raw := query.Get("limit"); raw != "" {
		parsed, err := strconv.Atoi(raw)
		if err != nil || parsed < 1 || parsed > promptsMaxLimit {
			writeAPIError(w, http.StatusBadRequest, "invalid_limit", fmt.Sprintf("limit must be between 1 and %d", promptsMaxLimit))
			return
		}
		limit = parsed
	}
	text := strings.TrimSpace(query.Get("q"))
	if utf8.RuneCountInString(text) > promptsMaxQuery {
		writeAPIError(w, http.StatusBadRequest, "invalid_query", fmt.Sprintf("q must be at most %d characters", promptsMaxQuery))
		return
	}
	before, err := registry.ParseJournalPromptCursor(query.Get("before"))
	if err != nil {
		writeAPIError(w, http.StatusBadRequest, "invalid_cursor", err.Error())
		return
	}
	prompts, next, err := d.typedPrompts(strings.TrimSpace(query.Get("sessionId")), text, before, limit)
	if err != nil {
		writeAPIError(w, http.StatusInternalServerError, "internal_error", fmt.Sprintf("read prompts: %s", err))
		return
	}
	writeDashboardJSON(w, http.StatusOK, map[string]any{"prompts": prompts, "nextBefore": next.String()})
}

// typedPrompts reads journal user messages in batches until it has limit
// typed prompts. It stops after promptsScanRows rows and returns the cursor
// it reached, so a sparse match costs a bounded read per request.
func (d *Daemon) typedPrompts(sessionID, text string, before registry.JournalPromptCursor, limit int) ([]promptItem, registry.JournalPromptCursor, error) {
	prompts := make([]promptItem, 0, limit)
	scanned := 0
	for {
		batch, err := d.Registry.JournalPrompts(registry.JournalPromptQuery{SessionID: sessionID, Text: text, Before: before, Limit: promptsScanBatch})
		if err != nil {
			return nil, registry.JournalPromptCursor{}, err
		}
		for index, row := range batch {
			if prompt, ok := d.typedPrompt(row, text); ok {
				prompts = append(prompts, prompt)
			}
			if len(prompts) == limit {
				if index == len(batch)-1 && len(batch) < promptsScanBatch {
					return prompts, registry.JournalPromptCursor{}, nil
				}
				return prompts, row.Cursor, nil
			}
		}
		scanned += len(batch)
		if len(batch) < promptsScanBatch {
			return prompts, registry.JournalPromptCursor{}, nil
		}
		before = batch[len(batch)-1].Cursor
		if scanned >= promptsScanRows {
			return prompts, before, nil
		}
	}
}

// A message recorded as the person's is their words whatever it opens with.
// Any other row may carry a sender's envelope, which is not part of the
// prompt, so a search must match the words with the registry's ASCII-only
// case folding.
func (d *Daemon) typedPrompt(row registry.JournalPrompt, query string) (promptItem, bool) {
	body := row.Body
	if row.Truncated && row.BodyRef != "" {
		if full, _, err := d.Registry.SessionJournalBody(row.SessionID, row.BodyRef, 0, promptsMaxBodyBytes); err == nil {
			body = string(full)
		}
	}
	if !isTypedPrompt(body) {
		return promptItem{}, false
	}
	sender, words := "", body
	if row.Origin != surface.OriginPerson {
		sender, words = surface.PromptWords(body)
	}
	if sender != "" && !strings.Contains(asciiLower(words), asciiLower(query)) {
		return promptItem{}, false
	}
	return promptItem{SessionID: row.SessionID, ItemID: row.ItemID, TurnID: row.TurnID, TS: row.TS, Text: words, Sender: sender}, true
}

func asciiLower(text string) string {
	return strings.Map(func(r rune) rune {
		if 'A' <= r && r <= 'Z' {
			return r + 'a' - 'A'
		}
		return r
	}, text)
}

// isTypedPrompt reports whether a user-role message is text a person typed.
// Journal rows written before their provider marked injections carry no
// origin, so the injected wrappers are recognised by their text; a person's
// own built-in commands, such as /compact, are not prompts either.
func isTypedPrompt(text string) bool {
	return claudesurface.IsTypedHumanPrompt(text)
}
