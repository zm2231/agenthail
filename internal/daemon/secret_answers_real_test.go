package daemon

import (
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/codextest"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/registry/registrytest"
	"github.com/zm2231/agenthail/internal/surface/codexsurface"
	"github.com/zm2231/agenthail/internal/testkit"
)

type secretAskingModel struct{ answered chan string }

func (m *secretAskingModel) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	body, _ := io.ReadAll(r.Body)
	w.Header().Set("Content-Type", "text/event-stream")
	send := func(event map[string]any) {
		data, _ := json.Marshal(event)
		fmt.Fprintf(w, "event: %s\ndata: %s\n\n", event["type"], data)
	}
	item := map[string]any{"type": "function_call", "id": "fc_1", "call_id": "call_1", "name": "request_user_input",
		"arguments": `{"questions":[{"id":"tok","header":"Token","question":"` + tokenQuestion + `","isSecret":true,"options":[{"label":"Skip","description":"no token"},{"label":"Later","description":"ask later"}]}]}`}
	if strings.Contains(string(body), "function_call_output") {
		select {
		case m.answered <- string(body):
		default:
		}
		item = map[string]any{"type": "message", "role": "assistant", "id": "msg_1", "content": []any{map[string]any{"type": "output_text", "text": "Deployed."}}}
	}
	send(map[string]any{"type": "response.created", "response": map[string]any{"id": "resp_1"}})
	send(map[string]any{"type": "response.output_item.done", "item": item})
	send(map[string]any{"type": "response.completed", "response": map[string]any{"id": "resp_1", "usage": map[string]any{"input_tokens": 10, "output_tokens": 1, "total_tokens": 11, "input_tokens_details": map[string]any{"cached_tokens": 0}, "output_tokens_details": map[string]any{"reasoning_tokens": 0}}}})
}

func TestARealCodexsSecretAnswerReachesItsModelAndIsKeptNowhere(t *testing.T) {
	model := &secretAskingModel{answered: make(chan string, 1)}
	real := codextest.StartRealWith(t, model, "[features]\ndefault_mode_request_user_input = true\n")
	store, err := registry.Open(registrytest.Path(t))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { store.Close() })
	h, _ := runDaemon(t, store, codexsurface.NewCodexIn(codexsurface.CodexHome{Codex: real.CodexHome, State: filepath.Join(real.Home, ".agenthail")}, ""))
	status, payload := h.request(http.MethodPost, "/api/v1/actions", map[string]any{"action": "session-create", "surface": "codex", "message": "Deploy the service", "cwd": t.TempDir()})
	var created struct {
		Session struct {
			ID string `json:"id"`
		} `json:"session"`
	}
	if err := json.Unmarshal(payload, &created); err != nil || created.Session.ID == "" {
		t.Fatalf("create status=%d body=%s err=%v", status, payload, err)
	}
	id := created.Session.ID
	var askID string
	testkit.Eventually(t, "the question to be an open ask", 30*time.Second, func() bool {
		open, _ := store.OpenPermissionAsks(id)
		if len(open) == 1 {
			askID = open[0].ID
		}
		return askID != ""
	})
	if status, body := h.keyed(t, "token-once", map[string]any{"action": "respond", "sessionId": id, "requestId": askID, "decision": map[string]any{"answers": map[string]string{tokenQuestion: fakeSecret}}}); status != http.StatusOK {
		t.Fatalf("respond status=%d body=%s", status, body)
	}
	select {
	case got := <-model.answered:
		if !strings.Contains(got, fakeSecret) {
			t.Fatal("the model did not get the answer")
		}
	case <-time.After(30 * time.Second):
		t.Fatal("the model was not asked again after the answer")
	}
	stream := h.streamed(t, "/api/v1/session-stream?id="+url.QueryEscape(id)+"&after=0", func(read string) bool { return strings.Contains(read, "Deployed.") })
	if holdsText([]byte(stream), fakeSecret, 2) || !strings.Contains(stream, "Answer not shown") {
		t.Error("the session stream shows the secret answer, or does not say it is withheld")
	}
	if places := registryPlacesHolding(t, store, fakeSecret); len(places) > 0 {
		t.Errorf("the registry holds the secret answer in %v", places)
	}
}
