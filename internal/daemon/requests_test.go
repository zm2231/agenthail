package daemon

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/zm2231/agenthail/internal/claudehost"
	"github.com/zm2231/agenthail/internal/claudehost/claudehosttest"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/claudesurface"
	"github.com/zm2231/agenthail/internal/testkit"
)

func deviceToken(t *testing.T, r *registry.Registry, name string, scopes ...string) string {
	t.Helper()
	pairing, err := r.CreateDevicePairing(name, scopes, time.Minute)
	if err != nil {
		t.Fatal(err)
	}
	_, token, err := r.CompleteDevicePairing(pairing.Secret, name, "")
	if err != nil {
		t.Fatal(err)
	}
	return token
}

func apiCall(t *testing.T, handler http.Handler, method, path, token string, body any) *httptest.ResponseRecorder {
	t.Helper()
	var reader *bytes.Reader
	if body != nil {
		data, _ := json.Marshal(body)
		reader = bytes.NewReader(data)
	} else {
		reader = bytes.NewReader(nil)
	}
	request := httptest.NewRequest(method, path, reader)
	request.Header.Set("Authorization", "Bearer "+token)
	response := httptest.NewRecorder()
	handler.ServeHTTP(response, request)
	return response
}

func historyOf(t *testing.T, r *registry.Registry, sessionID, kind string) []registry.HistoryEntry {
	t.Helper()
	entries, err := r.ListHistory(200, sessionID)
	if err != nil {
		t.Fatal(err)
	}
	var out []registry.HistoryEntry
	for _, entry := range entries {
		if entry.Kind == kind {
			out = append(out, entry)
		}
	}
	return out
}

func TestAPhoneAnswersAHostSessionsPermissionRequestOnceAndHistoryNamesIt(t *testing.T) {
	fixture := claudehosttest.New(t, "")
	client := fixture.Start(t)
	id := uuid.NewString()
	fixture.Open(t, client, id)
	claude := claudesurface.NewClaude(nil, fixture.Home)
	session := hostedSession(t, claude, id)
	r := hostRegistry(t)
	if err := r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	d := newTestDaemon(t, r, []surface.Surface{claude})
	handler := dashboardRouter(d)
	phone := deviceToken(t, r, "Phone", "read", "control")
	reader := deviceToken(t, r, "Watcher", "read")

	if response := apiCall(t, handler, http.MethodPost, "/api/v1/actions", phone, map[string]any{"action": "send", "sessionId": id, "message": "TOOL", "author": "person"}); response.Code != http.StatusOK {
		t.Fatalf("send status=%d body=%s", response.Code, response.Body.String())
	}
	var state struct {
		PermissionMode string            `json:"permissionMode"`
		Requests       []surface.Request `json:"requests"`
	}
	testkit.Eventually(t, "the open request", 15*time.Second, func() bool {
		response := apiCall(t, handler, http.MethodGet, "/api/v1/requests?sessionId="+id, reader, nil)
		if response.Code != http.StatusOK || json.Unmarshal(response.Body.Bytes(), &state) != nil {
			t.Fatalf("requests status=%d body=%s", response.Code, response.Body.String())
		}
		return len(state.Requests) == 1
	})
	request := state.Requests[0]
	stored, err := r.Session(id)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := d.observeTurn(context.Background(), claude, stored); err != nil {
		t.Fatal(err)
	}
	if waiting, _, err := recordedWait(r, id); err != nil || waiting == nil || waiting.ID != request.ID || waiting.Kind != surface.WaitingApproval {
		t.Fatalf("waiting = %+v, %v, want request %s", waiting, err, request.ID)
	}

	behavior := map[string]any{"action": "respond", "sessionId": id, "requestId": request.ID, "decision": map[string]any{"behavior": "allow"}}
	assertAPIV1Error(t, apiCall(t, handler, http.MethodPost, "/api/v1/actions", phone, behavior), http.StatusBadRequest, "invalid_request")
	respond := map[string]any{"action": "respond", "sessionId": id, "requestId": request.ID, "decision": map[string]any{"choices": []string{"allow"}}}
	assertAPIV1Error(t, apiCall(t, handler, http.MethodPost, "/api/v1/actions", reader, respond), http.StatusUnauthorized, "unauthorized")
	response := apiCall(t, handler, http.MethodPost, "/api/v1/actions", phone, respond)
	if response.Code != http.StatusOK || !bytes.Contains(response.Body.Bytes(), []byte(`"outcome":"allowed"`)) {
		t.Fatalf("respond status=%d body=%s", response.Code, response.Body.String())
	}
	if waiting, _, err := recordedWait(r, id); err != nil || waiting != nil {
		t.Fatalf("waiting after the answer = %+v, %v", waiting, err)
	}
	assertAPIV1Error(t, apiCall(t, handler, http.MethodPost, "/api/v1/actions", phone, respond), http.StatusConflict, "stale")
	testkit.Eventually(t, "the allowed turn", 15*time.Second, func() bool {
		turns := fixture.Turns(t, id)
		return len(turns) == 1 && turns[0].Reply == "tool:allow:"
	})
	testkit.Eventually(t, "the answer in history", 15*time.Second, func() bool { return len(historyOf(t, r, id, "request-allowed")) > 0 })
	answered := historyOf(t, r, id, "request-allowed")
	if len(answered) != 1 || answered[0].Message != request.ID || answered[0].Result != "answered by device Phone" {
		t.Fatalf("history = %+v", answered)
	}
}

func TestAPhoneAnswersAPermissionRequestWhileItsClaudeRewritesItsSessionRecord(t *testing.T) {
	fixture := claudehosttest.New(t, "")
	client := fixture.Start(t)
	id := uuid.NewString()
	fixture.Open(t, client, id)
	claude := claudesurface.NewClaude(nil, fixture.Home)
	session := hostedSession(t, claude, id)
	r := hostRegistry(t)
	if err := r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	d := newTestDaemon(t, r, []surface.Surface{claude})
	handler := dashboardRouter(d)
	phone := deviceToken(t, r, "Phone", "read", "control")

	if response := apiCall(t, handler, http.MethodPost, "/api/v1/actions", phone, map[string]any{"action": "send", "sessionId": id, "message": "TOOL", "author": "person"}); response.Code != http.StatusOK {
		t.Fatalf("send status=%d body=%s", response.Code, response.Body.String())
	}
	record := filepath.Join(fixture.Home, ".claude", "sessions", strconv.Itoa(session.PID)+".json")
	testkit.Eventually(t, "the record of the waiting process", 15*time.Second, func() bool {
		data, err := os.ReadFile(record)
		var fields map[string]any
		return err == nil && json.Unmarshal(data, &fields) == nil && fields["status"] == "waiting"
	})
	var state struct {
		Requests []surface.Request `json:"requests"`
	}
	testkit.Eventually(t, "the open request", 15*time.Second, func() bool {
		response := apiCall(t, handler, http.MethodGet, "/api/v1/requests?sessionId="+id, phone, nil)
		return response.Code == http.StatusOK && json.Unmarshal(response.Body.Bytes(), &state) == nil && len(state.Requests) == 1
	})
	// Claude rewrites its record in place, leaving it empty for a moment.
	if err := os.WriteFile(record, nil, 0o600); err != nil {
		t.Fatal(err)
	}

	respond := map[string]any{"action": "respond", "sessionId": id, "requestId": state.Requests[0].ID, "decision": map[string]any{"choices": []string{"allow"}}}
	response := apiCall(t, handler, http.MethodPost, "/api/v1/actions", phone, respond)
	if response.Code != http.StatusOK || !bytes.Contains(response.Body.Bytes(), []byte(`"outcome":"allowed"`)) {
		t.Fatalf("respond status=%d body=%s", response.Code, response.Body.String())
	}
	testkit.Eventually(t, "the allowed turn", 15*time.Second, func() bool {
		turns := fixture.Turns(t, id)
		return len(turns) == 1 && turns[0].Reply == "tool:allow:"
	})
}

func TestAPermissionModeChangeTakesTheCreationGuardAndIsRecordedWithWhoChangedIt(t *testing.T) {
	fixture := claudehosttest.New(t, "")
	client := fixture.Start(t)
	id := uuid.NewString()
	fixture.Open(t, client, id)
	claude := claudesurface.NewClaude(nil, fixture.Home)
	session := hostedSession(t, claude, id)
	r := hostRegistry(t)
	if err := r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	d := newTestDaemon(t, r, []surface.Surface{claude})
	handler := dashboardRouter(d)
	phone := deviceToken(t, r, "Phone", "read", "control")
	reader := deviceToken(t, r, "Watcher", "read")

	change := map[string]any{"action": "permission-mode", "sessionId": id, "permissionMode": "bypassPermissions"}
	assertAPIV1Error(t, apiCall(t, handler, http.MethodPost, "/api/v1/actions", reader, change), http.StatusUnauthorized, "unauthorized")
	if response := apiCall(t, handler, http.MethodPost, "/api/v1/actions", phone, map[string]any{"action": "permission-mode", "sessionId": id, "permissionMode": "yolo"}); response.Code == http.StatusOK {
		t.Fatalf("an unknown mode was accepted: %s", response.Body.String())
	}
	if response := apiCall(t, handler, http.MethodPost, "/api/v1/actions", phone, change); response.Code != http.StatusOK {
		t.Fatalf("permission-mode status=%d body=%s", response.Code, response.Body.String())
	}
	if response := apiCall(t, handler, http.MethodPost, "/api/v1/actions", "secret", map[string]any{"action": "model", "sessionId": id, "model": "opus"}); response.Code != http.StatusOK {
		t.Fatalf("model status=%d body=%s", response.Code, response.Body.String())
	}
	response := apiCall(t, handler, http.MethodGet, "/api/v1/requests?sessionId="+id, reader, nil)
	if response.Code != http.StatusOK || !bytes.Contains(response.Body.Bytes(), []byte(`"permissionMode":"bypassPermissions"`)) {
		t.Fatalf("requests status=%d body=%s", response.Code, response.Body.String())
	}
	if changed := historyOf(t, r, id, "permission-mode"); len(changed) != 1 || changed[0].Message != "bypassPermissions" || changed[0].Result != "changed by device Phone" {
		t.Fatalf("permission-mode history = %+v", changed)
	}
	if changed := historyOf(t, r, id, "model"); len(changed) != 1 || changed[0].Message != "opus" || changed[0].Result != "changed by the dashboard" {
		t.Fatalf("model history = %+v", changed)
	}
	if stored, err := r.Session(id); err != nil || stored.ConfiguredModel != "opus" {
		t.Fatalf("stored = %+v, %v", stored, err)
	}
}

func TestAHostRequestAsksForACatalogPassAtOnce(t *testing.T) {
	fixture := claudehosttest.New(t, "")
	client := fixture.Start(t)
	id := uuid.NewString()
	fixture.Open(t, client, id)
	d := newTestDaemon(t, hostRegistry(t), nil)
	d.SetClaudeHost(fixture.Manager(t, "test"))
	ctx, cancel := context.WithCancel(context.Background())
	watched := make(chan struct{})
	go func() {
		defer close(watched)
		d.watchClaudeHostRequests(ctx)
	}()
	t.Cleanup(func() {
		cancel()
		<-watched
	})
	time.Sleep(300 * time.Millisecond)
	select {
	case <-d.catalogNudge:
	default:
	}
	if _, err := client.Send(ctx, claudehost.SendRequest{SessionID: id, UUID: uuid.NewString(), Text: "TOOL", Origin: &claudehost.Origin{Kind: "human"}}); err != nil {
		t.Fatal(err)
	}
	select {
	case <-d.catalogNudge:
	case <-time.After(5 * time.Second):
		t.Fatal("an opened request did not ask for a catalog pass")
	}
}

func TestTheCatalogPassAHostRequestAsksForSeesTheRequest(t *testing.T) {
	fixture := claudehosttest.New(t, "")
	client := fixture.Start(t)
	id := uuid.NewString()
	fixture.Open(t, client, id)
	claude := claudesurface.NewClaude(nil, fixture.Home)
	session := hostedSession(t, claude, id)
	d := newTestDaemon(t, hostRegistry(t), []surface.Surface{claude})
	d.SetClaudeHost(fixture.Manager(t, "test"))
	ctx, cancel := context.WithCancel(context.Background())
	watched := make(chan struct{})
	go func() {
		defer close(watched)
		d.watchClaudeHostRequests(ctx)
	}()
	t.Cleanup(func() {
		cancel()
		<-watched
	})
	time.Sleep(300 * time.Millisecond)
	select {
	case <-d.catalogNudge:
	default:
	}
	if observed, err := claude.Observe(ctx, &session); err != nil || observed.WaitingOn != nil {
		t.Fatalf("before the request observed=%+v err=%v", observed, err)
	}
	if _, err := client.Send(ctx, claudehost.SendRequest{SessionID: id, UUID: uuid.NewString(), Text: "TOOL", Origin: &claudehost.Origin{Kind: "human"}}); err != nil {
		t.Fatal(err)
	}
	select {
	case <-d.catalogNudge:
	case <-time.After(5 * time.Second):
		t.Fatal("an opened request did not ask for a catalog pass")
	}
	if observed, err := claude.Observe(ctx, &session); err != nil || observed.WaitingOn == nil {
		t.Fatalf("the pass the request asked for observed=%+v err=%v", observed, err)
	}
}

func TestTheDashboardOffersAHostSessionNoRemoteControlCommands(t *testing.T) {
	fixture := claudehosttest.New(t, "")
	client := fixture.Start(t)
	id := uuid.NewString()
	fixture.Open(t, client, id)
	claude := claudesurface.NewClaude(nil, fixture.Home)
	session := hostedSession(t, claude, id)
	r := hostRegistry(t)
	if err := r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	if caps := surface.EffectiveCapabilities(claude, &session); caps.Commands || !caps.Model {
		t.Fatalf("capabilities = %+v", caps)
	}
	handler := newTestDaemon(t, r, []surface.Surface{claude}).dashboardHandler(&dashboardServer{token: "secret"})
	for _, action := range []string{"status", "context", "usage", "effort", "rename"} {
		response := apiCall(t, handler, http.MethodPost, "/api/v1/actions", "secret", map[string]any{"action": action, "sessionId": id, "message": "high"})
		if response.Code != http.StatusBadRequest || !strings.Contains(response.Body.String(), "Remote Control commands") {
			t.Fatalf("%s status=%d body=%s", action, response.Code, response.Body.String())
		}
	}
}

func TestAWaitingHostRequestPushNamesOnlyTheRequestAndTheButtonsComeFromTheMac(t *testing.T) {
	fixture := claudehosttest.New(t, "")
	client := fixture.Start(t)
	id := uuid.NewString()
	fixture.Open(t, client, id)
	claude := claudesurface.NewClaude(nil, fixture.Home)
	session := hostedSession(t, claude, id)
	r := hostRegistry(t)
	if err := r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	pushes := newPushRecorder(t, r)
	d := newTestDaemon(t, r, []surface.Surface{claude})
	d.SetClaudeHost(fixture.Manager(t, "test"))
	ctx, cancel := context.WithCancel(context.Background())
	watched := make(chan struct{})
	go func() {
		defer close(watched)
		d.watchClaudeHostRequests(ctx)
	}()
	t.Cleanup(func() {
		cancel()
		<-watched
	})
	handler := dashboardRouter(d)
	phone := deviceToken(t, r, "Phone", "read", "control")
	ask := func(message string) map[string]string {
		t.Helper()
		before := pushes.count("session.waiting")
		if response := apiCall(t, handler, http.MethodPost, "/api/v1/actions", phone, map[string]any{"action": "send", "sessionId": id, "message": message, "author": "person"}); response.Code != http.StatusOK {
			t.Fatalf("send status=%d body=%s", response.Code, response.Body.String())
		}
		// A message sent as the last turn ends waits in the queue until an
		// observation finds the session idle, as the daemon's scan would.
		var observed surface.Session
		for deadline := time.Now().Add(15 * time.Second); pushes.count("session.waiting") <= before; time.Sleep(10 * time.Millisecond) {
			if time.Now().After(deadline) {
				t.Fatalf("timed out waiting for the waiting push for %q; %s", message, waitingDiagnosis(t, r, fixture, observed))
			}
			stored, err := r.Session(id)
			if err != nil {
				t.Fatal(err)
			}
			d.observeSession(context.Background(), claude, stored)
			observed = *stored
		}
		return pushes.all("session.waiting")[before]
	}
	fetch := func(requestID string) openRequestView {
		t.Helper()
		response := apiCall(t, handler, http.MethodGet, "/api/v1/requests?sessionId="+id, phone, nil)
		var state struct {
			Requests []openRequestView `json:"requests"`
		}
		if response.Code != http.StatusOK || json.Unmarshal(response.Body.Bytes(), &state) != nil {
			t.Fatalf("requests status=%d body=%s", response.Code, response.Body.String())
		}
		for _, request := range state.Requests {
			if request.ID == requestID {
				return request
			}
		}
		t.Fatalf("request %s is not open: %s", requestID, response.Body.String())
		return openRequestView{}
	}
	asked := notificationSurfaceName(surface.KindClaude) + " asks you a question"
	approvalAsked := notificationSurfaceName(surface.KindClaude) + " needs your approval"
	reply := func(requestID, choice, message string) *httptest.ResponseRecorder {
		return apiCall(t, handler, http.MethodPost, "/api/v1/actions", phone, map[string]any{"action": "respond", "sessionId": id, "requestId": requestID, "decision": map[string]any{"choices": []string{choice}, "message": message}})
	}
	choose := func(requestID, choice string) *httptest.ResponseRecorder { return reply(requestID, choice, "") }

	push := ask("QUESTION")
	if push["requestId"] == "" || push["message"] != asked || push["actions"] != "" {
		t.Fatalf("question push = %+v", push)
	}
	for field, value := range push {
		if strings.Contains(value, "color") || strings.Contains(value, "Blue") {
			t.Fatalf("the push carries what the request asks in %s: %q", field, value)
		}
	}
	question := fetch(push["requestId"])
	if question.Prompt != "Which color?" || len(question.Actions) != 3 || question.Actions[1] != (surface.RequestAction{ID: "o1", Title: "Blue"}) || question.Actions[2].ID != "reply" {
		t.Fatalf("question = %+v", question)
	}
	if response := choose(push["requestId"], "allow"); response.Code != http.StatusBadRequest {
		t.Fatalf("a choice the question does not offer status=%d body=%s", response.Code, response.Body.String())
	}
	if response := choose(push["requestId"], "o1"); response.Code != http.StatusOK || !bytes.Contains(response.Body.Bytes(), []byte(`"outcome":"answered"`)) {
		t.Fatalf("o1 status=%d body=%s", response.Code, response.Body.String())
	}
	assertAPIV1Error(t, choose(push["requestId"], "o0"), http.StatusConflict, "stale")
	testkit.Eventually(t, "the answered turn", 15*time.Second, func() bool {
		turns := fixture.Turns(t, id)
		return len(turns) == 1 && turns[0].Reply == `question:allow:{"Which color?":"Blue"}`
	})

	push = ask("TOOL")
	if push["requestId"] == "" || push["message"] != approvalAsked || push["actions"] != "" {
		t.Fatalf("approval push = %+v", push)
	}
	if approval := fetch(push["requestId"]); len(approval.Actions) != 3 || approval.Actions[0].ID != "allow" || approval.Actions[1].ID != "deny" || approval.Actions[2].ID != "reply" || approval.Prompt == "" {
		t.Fatalf("approval = %+v", approval)
	}
	if response := choose(push["requestId"], "deny"); response.Code != http.StatusOK || !bytes.Contains(response.Body.Bytes(), []byte(`"outcome":"denied"`)) {
		t.Fatalf("deny status=%d body=%s", response.Code, response.Body.String())
	}
	testkit.Eventually(t, "the denial in history", 15*time.Second, func() bool { return len(historyOf(t, r, id, "request-denied")) > 0 })
	if denied := historyOf(t, r, id, "request-denied"); len(denied) != 1 || denied[0].Result != "answered by device Phone" {
		t.Fatalf("history = %+v", denied)
	}

	push = ask("QUESTION typed")
	if response := reply(push["requestId"], "reply", " "); response.Code != http.StatusBadRequest {
		t.Fatalf("an empty reply status=%d body=%s", response.Code, response.Body.String())
	}
	if response := reply(push["requestId"], "reply", "Green"); response.Code != http.StatusOK || !bytes.Contains(response.Body.Bytes(), []byte(`"outcome":"answered"`)) {
		t.Fatalf("reply status=%d body=%s", response.Code, response.Body.String())
	}
	testkit.Eventually(t, "the typed answer", 15*time.Second, func() bool {
		turns := fixture.Turns(t, id)
		return len(turns) == 3 && turns[2].Reply == `question:allow:{"Which color?":"Green"}`
	})

	push = ask("TOOL typed")
	if response := reply(push["requestId"], "reply", "use the staging host"); response.Code != http.StatusOK || !bytes.Contains(response.Body.Bytes(), []byte(`"outcome":"denied"`)) {
		t.Fatalf("deny with a message status=%d body=%s", response.Code, response.Body.String())
	}
	testkit.Eventually(t, "the denied turn", 15*time.Second, func() bool {
		turns := fixture.Turns(t, id)
		return len(turns) == 4 && turns[3].Reply == "tool:deny:use the staging host"
	})

	push = ask("QUESTIONS")
	if push["requestId"] == "" || push["message"] != asked {
		t.Fatalf("two-question push = %+v", push)
	}
	if questions := fetch(push["requestId"]); questions.Prompt != "Which color?" || len(questions.Actions) != 0 {
		t.Fatalf("two questions = %+v", questions)
	}
	if response := reply(push["requestId"], "reply", "Green"); response.Code != http.StatusBadRequest {
		t.Fatalf("a reply to two questions status=%d body=%s", response.Code, response.Body.String())
	}
}

func TestElsewhereWaitingMessageNamesEachKind(t *testing.T) {
	for kind, want := range map[surface.WaitingKind]string{
		surface.WaitingQuestion: "builder asks you a question",
		surface.WaitingInput:    "builder needs your input",
		surface.WaitingApproval: "builder needs your approval",
		surface.WaitingDialog:   "builder has a dialog open in its terminal",
	} {
		if got := elsewhereWaitingMessage("builder", surface.Waiting{Kind: kind, Answerable: true}, surface.RuntimeClaudeHost, true); got != want {
			t.Errorf("%s: %q, want %q", kind, got, want)
		}
	}
}

// A prompt Agenthail does not hold names where it is answered, or how to
// clear it when nothing shows it.
func TestElsewhereWaitingMessageSaysWhereAnUnheldPromptIsAnswered(t *testing.T) {
	for _, test := range []struct {
		runtime     surface.RuntimeKind
		restartable bool
		kind        surface.WaitingKind
		want        string
	}{
		{surface.RuntimeClaudeCLI, false, surface.WaitingApproval, "builder needs your approval in its terminal"},
		{surface.RuntimeClaudeCLI, false, surface.WaitingQuestion, "builder asks you a question in its terminal"},
		{surface.RuntimeCodexDesktop, false, surface.WaitingInput, "builder needs your input. Agenthail can't answer it; answer it where it runs"},
		{surface.RuntimeClaudeHost, true, surface.WaitingApproval, "builder is waiting on a prompt Agenthail can't reach. Stop and resume it to clear it"},
		{surface.RuntimeClaudeBackground, true, surface.WaitingQuestion, "builder is waiting on a prompt Agenthail can't reach. Stop and resume it to clear it"},
		{surface.RuntimeCodexAppServer, false, surface.WaitingApproval, "builder needs your approval. Agenthail can't answer it; answer it where it runs"},
		{surface.RuntimeClaudeCLI, false, surface.WaitingDialog, "builder has a dialog open in its terminal"},
	} {
		if got := elsewhereWaitingMessage("builder", surface.Waiting{Kind: test.kind}, test.runtime, test.restartable); got != test.want {
			t.Errorf("%s %s: %q, want %q", test.runtime, test.kind, got, test.want)
		}
	}
}

func waitingDiagnosis(t *testing.T, r *registry.Registry, fixture *claudehosttest.Fixture, session surface.Session) string {
	t.Helper()
	id := session.ID
	observed := fmt.Sprintf("last observed status=%s waitingOn=%+v queued=%d", session.Status, session.WaitingOn, r.QueueCount(id))
	recorded, announced, err := recordedWait(r, id)
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	started := time.Now()
	listing, listErr := claudehost.NewClient(fixture.Home).List(ctx)
	var requests []string
	for _, session := range listing.Sessions {
		if session.SessionID == id {
			for _, request := range session.Requests {
				requests = append(requests, request.RequestID)
			}
		}
	}
	return fmt.Sprintf("%s; record=%+v announced=%v err=%v; host list took %s err=%v unanswered=%v requests=%v", observed, recorded, announced, err, time.Since(started).Round(time.Millisecond), listErr, listing.Unanswered, requests)
}

func TestAQuestionRequestIsAnsweredByTheIDsOfItsOptions(t *testing.T) {
	fixture := claudehosttest.New(t, "")
	client := fixture.Start(t)
	id := uuid.NewString()
	fixture.Open(t, client, id)
	claude := claudesurface.NewClaude(nil, fixture.Home)
	r := hostRegistry(t)
	if err := r.RecordObservedSession(hostedSession(t, claude, id)); err != nil {
		t.Fatal(err)
	}
	d := newTestDaemon(t, r, []surface.Surface{claude})
	handler := dashboardRouter(d)
	phone := deviceToken(t, r, "Phone", "read", "control")
	if response := apiCall(t, handler, http.MethodPost, "/api/v1/actions", phone, map[string]any{"action": "send", "sessionId": id, "message": "QUESTIONS", "author": "person"}); response.Code != http.StatusOK {
		t.Fatalf("send status=%d body=%s", response.Code, response.Body.String())
	}
	var state struct {
		Requests []surface.Request `json:"requests"`
	}
	testkit.Eventually(t, "the open question", 15*time.Second, func() bool {
		response := apiCall(t, handler, http.MethodGet, "/api/v1/requests?sessionId="+id, phone, nil)
		if response.Code != http.StatusOK || json.Unmarshal(response.Body.Bytes(), &state) != nil {
			t.Fatalf("requests status=%d body=%s", response.Code, response.Body.String())
		}
		return len(state.Requests) == 1
	})
	request := state.Requests[0]
	if len(request.Questions) != 2 || request.Questions[0].Options[1].ID != "q0o1" || request.Questions[1].Options[0].ID != "q1o0" {
		t.Fatalf("questions %+v, want every option named by an id", request.Questions)
	}
	partial := map[string]any{"action": "respond", "sessionId": id, "requestId": request.ID, "decision": map[string]any{"choices": []string{"q0o1"}}}
	if response := apiCall(t, handler, http.MethodPost, "/api/v1/actions", phone, partial); response.Code != http.StatusBadRequest {
		t.Fatalf("partial status=%d body=%s, want a question left unanswered refused", response.Code, response.Body.String())
	}
	respond := map[string]any{"action": "respond", "sessionId": id, "requestId": request.ID, "decision": map[string]any{"choices": []string{"q0o1", "q1o0"}}}
	if response := apiCall(t, handler, http.MethodPost, "/api/v1/actions", phone, respond); response.Code != http.StatusOK {
		t.Fatalf("respond status=%d body=%s", response.Code, response.Body.String())
	}
	testkit.Eventually(t, "the answered question", 15*time.Second, func() bool {
		turns := fixture.Turns(t, id)
		return len(turns) == 1 && turns[0].Reply != ""
	})
	if reply := fixture.Turns(t, id)[0].Reply; reply != `question:allow:{"Which color?":"Blue","Which size?":"S"}` {
		t.Fatalf("reply %q, want the labels the ids name", reply)
	}
}
