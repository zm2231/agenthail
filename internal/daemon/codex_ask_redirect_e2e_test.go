package daemon

import (
	"encoding/json"
	"net/http"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/codextest"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/registry/registrytest"
	"github.com/zm2231/agenthail/internal/surface/codexsurface"
	"github.com/zm2231/agenthail/internal/testkit"
)

func TestACodexQuestionThatWouldHoldTheTurnIsSentToAgenthailAskInstead(t *testing.T) {
	home := codextest.Home(t)
	lifecycle := codextest.InstallLifecycle(t, home, func(string, map[string]any) map[string]any { return nil })
	store, err := registry.Open(registrytest.Path(t))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { store.Close() })
	h, stop := runDaemon(t, store, codexsurface.NewCodex(unreachableDesktop))
	status, payload := h.request(http.MethodPost, "/api/v1/actions", map[string]any{"action": "session-create", "surface": "codex", "message": "Pick a color", "cwd": t.TempDir()})
	var created struct {
		Session struct {
			ID string `json:"id"`
		} `json:"session"`
	}
	if err := json.Unmarshal(payload, &created); status != http.StatusCreated || err != nil || created.Session.ID == "" {
		t.Fatalf("create status=%d body=%s err=%v", status, payload, err)
	}
	id := created.Session.ID
	if _, err := store.IssueSessionCredential(id, time.Now()); err != nil {
		t.Fatal(err)
	}
	question := map[string]any{
		"threadId": id, "turnId": "turn-1", "itemId": "call_q", "startedAtMs": float64(time.Now().UnixMilli()),
		"questions": []any{map[string]any{"id": "color", "question": "Which color?", "header": "Color", "options": []any{map[string]any{"label": "Red"}, map[string]any{"label": "Blue"}}}},
	}
	lifecycle.Daemon().OpenRequest(9, "item/tool/requestUserInput", question)
	stop()
	h, _ = runDaemon(t, store, codexsurface.NewCodex(unreachableDesktop))
	var answered map[string]any
	testkit.Eventually(t, "Codex to be answered with the way to ask", 15*time.Second, func() bool {
		h.request(http.MethodGet, "/api/v1/decisions", nil)
		for _, response := range lifecycle.Daemon().Responses() {
			if response["id"] == float64(9) {
				answered, _ = response["result"].(map[string]any)
				return true
			}
		}
		return false
	})
	text, _ := json.Marshal(answered)
	if !strings.Contains(string(text), "Ask with agenthail_ask instead") || !strings.Contains(string(text), `"color"`) {
		t.Fatalf("Codex was answered %s", text)
	}
}
