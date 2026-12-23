package daemon

import (
	"bufio"
	"bytes"
	"context"
	"crypto/sha256"
	"database/sql"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"log"
	"net/http"
	"net/url"
	"os"
	"regexp"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/klauspost/compress/zstd"

	"github.com/zm2231/agenthail/internal/codextest"
	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/registry/registrytest"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/codexsurface"
	"github.com/zm2231/agenthail/internal/testkit"
)

const (
	fakeSecret     = "NOT-A-REAL-TOKEN-zq81"
	tokenQuestion  = "What is the deploy token?"
	regionQuestion = "Which region?"
)

var base64Run = regexp.MustCompile(`[A-Za-z0-9+/_-]{16,}={0,2}`)

func holdsText(value []byte, text string, depth int) bool {
	if bytes.Contains(value, []byte(text)) {
		return true
	}
	if depth == 0 {
		return false
	}
	if bytes.HasPrefix(value, []byte{0x28, 0xb5, 0x2f, 0xfd}) {
		if decoder, err := zstd.NewReader(nil); err == nil {
			defer decoder.Close()
			if plain, err := decoder.DecodeAll(value, nil); err == nil && holdsText(plain, text, depth-1) {
				return true
			}
		}
	}
	for _, run := range base64Run.FindAll(value, -1) {
		if plain, err := base64.StdEncoding.DecodeString(string(run)); err == nil && holdsText(plain, text, depth-1) {
			return true
		}
	}
	return false
}

func registryPlacesHolding(t *testing.T, store *registry.Registry, text string) []string {
	t.Helper()
	var places []string
	for _, suffix := range []string{"", "-wal"} {
		data, err := os.ReadFile(store.Path() + suffix)
		if err != nil && !os.IsNotExist(err) {
			t.Fatal(err)
		}
		if bytes.Contains(data, []byte(text)) {
			places = append(places, "file"+suffix)
		}
	}
	db, err := sql.Open("sqlite", "file:"+store.Path()+"?mode=ro")
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	names, err := db.Query(`SELECT name FROM sqlite_schema WHERE type='table' AND sql NOT LIKE 'CREATE VIRTUAL%'`)
	if err != nil {
		t.Fatal(err)
	}
	var tables []string
	for names.Next() {
		var name string
		if err := names.Scan(&name); err != nil {
			t.Fatal(err)
		}
		tables = append(tables, name)
	}
	names.Close()
	if len(tables) < 20 {
		t.Fatalf("read only %d tables", len(tables))
	}
	for _, table := range tables {
		rows, err := db.Query(`SELECT * FROM "` + table + `"`)
		if err != nil {
			t.Fatal(err)
		}
		columns, _ := rows.Columns()
		for rows.Next() {
			values, targets := make([]sql.RawBytes, len(columns)), make([]any, len(columns))
			for i := range values {
				targets[i] = &values[i]
			}
			if err := rows.Scan(targets...); err != nil {
				t.Fatal(err)
			}
			for i, value := range values {
				if place := table + "." + columns[i]; holdsText(value, text, 3) && !slices.Contains(places, place) {
					places = append(places, place)
				}
			}
		}
		rows.Close()
	}
	return places
}

type secretHarness struct {
	codexQuestionHarness
	log     *lockedLog
	desktop *mirroredNotices
	pushes  *pushRecorder
	stop    func()
}

func newSecretHarness(t *testing.T) *secretHarness {
	t.Helper()
	items := &codexThreadItems{}
	lifecycle := codextest.InstallLifecycle(t, codextest.Home(t), items.respond)
	store, err := registry.Open(registrytest.Path(t))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { store.Close() })
	s := &secretHarness{codexQuestionHarness: codexQuestionHarness{lifecycle: lifecycle, items: items, store: store}, log: &lockedLog{}, pushes: newPushRecorder(t, store)}
	s.start(t)
	return s
}

func (s *secretHarness) start(t *testing.T) {
	t.Helper()
	s.h, s.stop = runDaemonWith(t, s.store, func(d *Daemon) {
		d.log = log.New(s.log, "", 0)
		s.desktop = recordDesktop(d)
	}, codexsurface.NewCodex(unreachableDesktop))
}

func (s *secretHarness) askMixed(t *testing.T, threadID string) string {
	t.Helper()
	return s.askCodex(t, threadID, []any{
		map[string]any{"id": "token", "question": tokenQuestion, "header": "Token", "isOther": true, "isSecret": true, "options": nil},
		map[string]any{"id": "region", "question": regionQuestion, "header": "Region", "isOther": true, "isSecret": false, "options": []any{map[string]any{"label": "East"}, map[string]any{"label": "West"}}},
	})
}

func (s *secretHarness) askCodex(t *testing.T, threadID string, questions []any) string {
	t.Helper()
	s.record(t, threadID, map[string]any{"type": "event_msg", "payload": map[string]any{"type": "task_started", "turn_id": "turn-1"}})
	arguments, _ := json.Marshal(map[string]any{"questions": questions})
	s.record(t, threadID, map[string]any{"type": "response_item", "payload": map[string]any{"type": "function_call", "name": "request_user_input", "call_id": "call_q", "arguments": string(arguments)}})
	s.lifecycle.Daemon().OpenRequest(9, "item/tool/requestUserInput", map[string]any{
		"threadId": threadID, "turnId": "turn-1", "itemId": "call_q", "startedAtMs": float64(time.Now().UnixMilli()), "questions": questions,
	})
	s.lifecycle.Daemon().SetActiveFlags(threadID, "waitingOnUserInput")
	return s.awaitOpenAsk(t, threadID).ID
}

func (s *secretHarness) awaitOpenAsk(t *testing.T, threadID string) registry.Ask {
	t.Helper()
	var open []registry.Ask
	testkit.Eventually(t, "the request to be an open ask", 15*time.Second, func() bool {
		s.h.request(http.MethodGet, "/api/v1/decisions", nil)
		open, _ = s.store.OpenPermissionAsks(threadID)
		return len(open) == 1
	})
	return open[0]
}

func (s *secretHarness) record(t *testing.T, threadID string, record map[string]any) {
	t.Helper()
	record["timestamp"] = time.Now().UTC().Format(time.RFC3339Nano)
	line, _ := json.Marshal(record)
	appendClaudeRecords(t, s.lifecycle.Daemon().RolloutPath(threadID), string(line))
}

func (s *secretHarness) codexAnswer(id float64) string {
	for _, response := range s.lifecycle.Daemon().Responses() {
		if response["id"] == id {
			encoded, _ := json.Marshal(response["result"])
			return string(encoded)
		}
	}
	return ""
}

func (h *runningDaemon) keyed(t *testing.T, key string, body map[string]any) (int, string) {
	t.Helper()
	encoded, _ := json.Marshal(body)
	request, err := http.NewRequest(http.MethodPost, h.server.URL+"/api/v1/actions", bytes.NewReader(encoded))
	if err != nil {
		t.Fatal(err)
	}
	request.Header.Set("Authorization", "Bearer "+e2eToken)
	request.Header.Set("Content-Type", "application/json")
	request.Header.Set(actionIdempotencyHeader, key)
	response, err := h.server.Client().Do(request)
	if err != nil {
		t.Fatal(err)
	}
	defer response.Body.Close()
	var reply bytes.Buffer
	_, _ = reply.ReadFrom(response.Body)
	return response.StatusCode, reply.String()
}

func (h *runningDaemon) streamed(t *testing.T, path string, until func(string) bool) string {
	t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	request, err := http.NewRequestWithContext(ctx, http.MethodGet, h.server.URL+path, nil)
	if err != nil {
		t.Fatal(err)
	}
	request.Header.Set("Authorization", "Bearer "+e2eToken)
	response, err := h.server.Client().Do(request)
	if err != nil {
		t.Fatal(err)
	}
	defer response.Body.Close()
	var read strings.Builder
	lines := bufio.NewReader(response.Body)
	for {
		line, err := lines.ReadString('\n')
		read.WriteString(line)
		if until(read.String()) {
			return read.String()
		}
		if err != nil {
			t.Fatalf("GET %s status=%d ended before it was done: %s", path, response.StatusCode, read.String())
		}
	}
}

func (s *secretHarness) mustNotShow(t *testing.T, threadID, askID string) {
	t.Helper()
	if places := registryPlacesHolding(t, s.store, fakeSecret); len(places) > 0 {
		t.Errorf("the registry holds the secret answer in %v", places)
	}
	id := url.QueryEscape(threadID)
	for _, path := range []string{"/api/v1/asks?id=" + askID, "/api/v1/requests?sessionId=" + id, "/api/v1/decisions", "/api/v1/snapshot", "/api/v1/session?id=" + id, "/api/v1/history", "/api/v1/session-timeline?id=" + id} {
		if _, body := s.h.request(http.MethodGet, path, nil); holdsText(body, fakeSecret, 2) {
			t.Errorf("GET %s shows the secret answer", path)
		}
	}
	if strings.Contains(s.log.String(), fakeSecret) {
		t.Error("the log shows the secret answer")
	}
	for _, notice := range s.desktop.list() {
		if strings.Contains(notice.message, fakeSecret) {
			t.Error("a desktop notification shows the secret answer")
		}
	}
	s.pushes.mu.Lock()
	defer s.pushes.mu.Unlock()
	if sent := fmt.Sprint(s.pushes.events); strings.Contains(sent, fakeSecret) {
		t.Error("a push shows the secret answer")
	}
}

func TestASecretAnswerReachesCodexAndIsKeptNowhere(t *testing.T) {
	s := newSecretHarness(t)
	id := s.create(t, "Deploy the service")
	askID := s.askMixed(t, id)
	answer := map[string]any{"action": "respond", "sessionId": id, "requestId": askID, "decision": map[string]any{"answers": map[string]string{tokenQuestion: fakeSecret, regionQuestion: "East"}}}

	misplaced := map[string]any{"action": "respond", "sessionId": id, "requestId": askID, "decision": map[string]any{"choices": []string{fakeSecret}}}
	if status, body := s.h.keyed(t, "misplaced", misplaced); status != http.StatusBadRequest || strings.Contains(body, fakeSecret) {
		t.Fatalf("a misplaced answer: status=%d body=%s", status, body)
	}
	status, first := s.h.keyed(t, "token-once", answer)
	if status != http.StatusOK {
		t.Fatalf("respond status=%d body=%s", status, first)
	}
	if got := s.codexAnswer(9); !strings.Contains(got, fakeSecret) || !strings.Contains(got, "East") {
		t.Fatalf("Codex was answered %s", got)
	}
	if _, again := s.h.keyed(t, "token-once", answer); again != first {
		t.Fatalf("a resend answered %s, want %s", again, first)
	}
	changed := map[string]any{"action": "respond", "sessionId": id, "requestId": askID, "decision": map[string]any{"answers": map[string]string{tokenQuestion: "another", regionQuestion: "East"}}}
	if status, _ := s.h.keyed(t, "token-once", changed); status != http.StatusConflict {
		t.Fatalf("the same key with another answer: status %d, want a conflict", status)
	}

	output, _ := json.Marshal(map[string]any{"answers": map[string]any{"token": map[string]any{"answers": []string{fakeSecret}}, "region": map[string]any{"answers": []string{"East"}}}})
	s.record(t, id, map[string]any{"type": "response_item", "payload": map[string]any{"type": "function_call_output", "call_id": "call_q", "output": string(output)}})
	s.record(t, id, map[string]any{"type": "response_item", "payload": map[string]any{"type": "message", "role": "assistant", "content": []any{map[string]any{"type": "output_text", "text": "Deployed."}}}})
	stream := s.h.streamed(t, "/api/v1/session-stream?id="+url.QueryEscape(id)+"&after=0", func(read string) bool { return strings.Contains(read, "Deployed.") })
	if holdsText([]byte(stream), fakeSecret, 2) || !strings.Contains(stream, "Answer not shown") {
		t.Errorf("the session stream shows the secret answer, or does not say it is withheld")
	}

	ask, _, err := s.store.Ask(askID)
	if err != nil {
		t.Fatal(err)
	}
	if ask.State != registry.AskAnswered || ask.AnsweredBy != registry.AskToPerson || ask.AnsweredVia == "" || ask.AnsweredAt.IsZero() || len(ask.Answer.Answers) != 1 || ask.Answer.Answers[regionQuestion] != "East" {
		t.Fatalf("the ask keeps %+v, want who, how, when and the ordinary answer", ask)
	}
	s.mustNotShow(t, id, askID)

	s.stop()
	s.start(t)
	if _, again := s.h.keyed(t, "token-once", answer); again != first {
		t.Fatalf("a resend after a restart answered %s, want %s", again, first)
	}
	s.h.streamed(t, "/api/v1/session-stream?id="+url.QueryEscape(id)+"&after=0", func(read string) bool { return strings.Contains(read, "Deployed.") })
	s.mustNotShow(t, id, askID)
}

func TestAnOrdinaryCodexAnswerIsKeptAndShownAsBefore(t *testing.T) {
	s := newSecretHarness(t)
	id := s.create(t, "Deploy the service")
	askID := s.askCodex(t, id, []any{map[string]any{"id": "region", "question": regionQuestion, "header": "Region", "isOther": true, "isSecret": false, "options": nil}})
	if status, body := s.h.keyed(t, "region-once", map[string]any{"action": "respond", "sessionId": id, "requestId": askID, "decision": map[string]any{"answers": map[string]string{regionQuestion: "East of here"}}}); status != http.StatusOK {
		t.Fatalf("respond status=%d body=%s", status, body)
	}
	s.record(t, id, map[string]any{"type": "response_item", "payload": map[string]any{"type": "function_call_output", "call_id": "call_q", "output": `{"answers":{"region":{"answers":["East of here"]}}}`}})
	s.h.streamed(t, "/api/v1/session-stream?id="+url.QueryEscape(id)+"&after=0", func(read string) bool { return strings.Contains(read, "East of here") })
	if ask, _, _ := s.store.Ask(askID); ask.Answer.Answers[regionQuestion] != "East of here" {
		t.Fatalf("the ask keeps %+v", ask.Answer)
	}
	if places := registryPlacesHolding(t, s.store, "East of here"); !slices.Contains(places, "asks.answer_json") {
		t.Fatalf("the search finds an ordinary answer only in %v, so it would miss a secret one", places)
	}
}

func TestASecretQuestionStaysCodexsAndGoesToThePersonWithNoReplyInItsNotification(t *testing.T) {
	s := newSecretHarness(t)
	lead := s.create(t, "Lead the work")
	id := s.createBy(t, lead, "Deploy the service")
	if _, err := s.store.IssueSessionCredential(id, time.Now()); err != nil {
		t.Fatal(err)
	}
	askID := s.askCodex(t, id, []any{map[string]any{"id": "token", "question": tokenQuestion, "header": "Token", "isOther": true, "isSecret": true, "options": nil}})
	testkit.Eventually(t, "the person to be told", 15*time.Second, func() bool { return len(s.desktop.list()) == 1 })
	notice := s.desktop.list()[0]
	if notice.requestID != askID || !notice.noReply || len(notice.actions) != 0 {
		t.Fatalf("notified %+v, want the request with no reply", notice)
	}
	ask, _, err := s.store.Ask(askID)
	if err != nil || ask.State != registry.AskOpen || ask.RoutedTo != registry.AskToPerson {
		t.Fatalf("ask %+v err=%v, want it open with the person", ask, err)
	}
	if got := s.codexAnswer(9); got != "" {
		t.Fatalf("Codex was answered %s for the person", got)
	}
}

func TestASecretQuestionThatHoldsNothingIsNotAnsweredInTheChat(t *testing.T) {
	s := newSecretHarness(t)
	id := s.create(t, "Plan the service")
	item := twoQuestionItem("call_two")
	item["questions"].([]any)[0].(map[string]any)["isSecret"] = true
	s.items.set(id, inTurn("turn-1", item))
	s.lifecycle.Daemon().CompleteTurn(id, twoQuestionDatabase)
	askID := s.h.awaitQuestionDecision(t, id).Requests[0].ID
	starts := len(s.inputs("turn/start", id))
	status, body := s.h.keyed(t, "async-once", map[string]any{"action": "respond", "sessionId": id, "requestId": askID, "decision": map[string]any{"answers": map[string]string{twoQuestionDatabase: fakeSecret, longQuestionTitle: "notes"}}})
	if status != http.StatusConflict || !strings.Contains(body, "answer it in Codex") {
		t.Fatalf("status=%d body=%s", status, body)
	}
	if sent := s.inputs("turn/start", id)[starts:]; len(sent) != 0 {
		t.Fatalf("the chat was sent %d messages", len(sent))
	}
	s.mustNotShow(t, id, askID)
}

func secretOnTheRemoteHost(t *testing.T) (local, remote *federationNode, qualified, askID string) {
	t.Helper()
	local, remote, record := pairedFederation(t)
	yes := true
	remote.fake.mu.Lock()
	remote.fake.open = map[string][]surface.Request{"remote-a": {{ID: "call_q", Kind: surface.WaitingQuestion, Tool: surface.CodexQuestionTool, Questions: []surface.Question{{Question: tokenQuestion, Secret: &yes}}}}}
	remote.fake.mu.Unlock()
	session, err := remote.reg.Session("remote-a")
	if err != nil {
		t.Fatal(err)
	}
	remote.daemon.syncWaits(*session, &surface.Waiting{Kind: surface.WaitingQuestion, ID: "call_q", Answerable: true})
	remote.daemon.background.wait()
	open, err := remote.reg.OpenPermissionAsks("remote-a")
	if err != nil || len(open) != 1 {
		t.Fatalf("open=%+v err=%v", open, err)
	}
	return local, remote, hosts.Qualify(record.ID, "remote-a"), open[0].ID
}

func TestASecretAnswerForwardedToAPairedHostIsKeptByNeitherWhenItsReplyIsLost(t *testing.T) {
	local, remote, qualified, askID := secretOnTheRemoteHost(t)
	answer := map[string]any{"action": "respond", "sessionId": qualified, "requestId": askID, "decision": map[string]any{"answers": map[string]string{tokenQuestion: fakeSecret}}}
	remote.gate.drops.Store(everyAnswer)
	if lost := local.keyedAction(t, "token-lost", answer); lost.Code != http.StatusGatewayTimeout {
		t.Fatalf("lost answer status=%d body=%s", lost.Code, lost.Body.String())
	}
	remote.gate.drops.Store(0)
	for name, node := range map[string]*federationNode{"forwarding": local, "holding": remote} {
		if places := registryPlacesHolding(t, node.reg, fakeSecret); len(places) > 0 {
			t.Errorf("the %s host holds the secret answer in %v", name, places)
		}
	}
	learned := local.keyedAction(t, "token-lost", answer)
	if learned.Code != http.StatusOK {
		t.Fatalf("resend status=%d body=%s, want the host's stored outcome", learned.Code, learned.Body.String())
	}
	remote.fake.mu.Lock()
	got := remote.fake.answered["remote-a/call_q"].Answers[tokenQuestion]
	remote.fake.mu.Unlock()
	if got != fakeSecret {
		t.Fatal("the answer did not reach the session")
	}
	for name, node := range map[string]*federationNode{"forwarding": local, "holding": remote} {
		if places := registryPlacesHolding(t, node.reg, fakeSecret); len(places) > 0 {
			t.Errorf("after the resend the %s host holds the secret answer in %v", name, places)
		}
	}
}

func TestAnAnswerThatNeverReachedThePairedHostIsDeliveredByTheResend(t *testing.T) {
	local, remote, qualified, askID := secretOnTheRemoteHost(t)
	answer := map[string]any{"action": "respond", "sessionId": qualified, "requestId": askID, "decision": map[string]any{"answers": map[string]string{tokenQuestion: fakeSecret}}}
	remote.gate.drops.Store(everyAnswer)
	_ = local.keyedAction(t, "token-lost", answer)
	remote.gate.drops.Store(0)
	execSQL(t, remote.reg, `DELETE FROM action_receipts`)
	execSQL(t, remote.reg, `UPDATE asks SET state='open',answer_json='',answered_by='',answered_via='',answered_at_ms=0,applied_at_ms=0 WHERE id=?`, askID)
	remote.fake.mu.Lock()
	remote.fake.answered = nil
	remote.fake.mu.Unlock()
	if resent := local.keyedAction(t, "token-lost", answer); resent.Code != http.StatusOK {
		t.Fatalf("resend status=%d body=%s", resent.Code, resent.Body.String())
	}
	remote.fake.mu.Lock()
	defer remote.fake.mu.Unlock()
	if remote.fake.answered["remote-a/call_q"].Answers[tokenQuestion] != fakeSecret {
		t.Fatal("the resend did not carry the answer")
	}
}

func execSQL(t *testing.T, store *registry.Registry, query string, args ...any) {
	t.Helper()
	db, err := sql.Open("sqlite", store.Path()+"?_pragma=busy_timeout(10000)")
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	if _, err := db.Exec(query, args...); err != nil {
		t.Fatal(err)
	}
}

func TestAResendAcrossTheUpgradeStillMatchesTheReceiptWrittenBeforeIt(t *testing.T) {
	s := newSecretHarness(t)
	id := s.create(t, "Deploy the service")
	answer := map[string]any{"action": "respond", "sessionId": id, "requestId": "ask-old", "decision": map[string]any{"answers": map[string]string{regionQuestion: "East"}}}
	if status, _ := s.h.keyed(t, "before-upgrade", answer); status == http.StatusOK {
		t.Fatal("an answer to no request succeeded")
	}
	canonical, _ := json.Marshal(answer)
	sum := sha256.Sum256(canonical)
	oldHash := hex.EncodeToString(sum[:])
	replay, _ := json.Marshal(actionReplay{Status: http.StatusOK, Headers: http.Header{"Content-Type": {"application/json"}}, Body: []byte(`{"ok":true,"result":"before the upgrade"}`)})
	execSQL(t, s.store, `UPDATE action_receipts SET request_hash=?,receipt=? WHERE idempotency_key LIKE '%before-upgrade'`, oldHash, replay)
	s.stop()
	s.start(t)
	if status, body := s.h.keyed(t, "before-upgrade", answer); status != http.StatusOK || !strings.Contains(body, "before the upgrade") {
		t.Fatalf("resend status=%d body=%s, want the stored outcome", status, body)
	}
	answer["decision"] = map[string]any{"answers": map[string]string{regionQuestion: "West"}}
	if status, _ := s.h.keyed(t, "before-upgrade", answer); status != http.StatusConflict {
		t.Fatalf("another answer under an old key: status %d, want a conflict", status)
	}
}

func TestAnAgentsSecretAnswerIsTakenAndKeptOutOfItsHostsRegistries(t *testing.T) {
	l := leadOnTheOtherHost(t)
	yes := true
	l.laptop.fake.mu.Lock()
	l.laptop.fake.open = map[string][]surface.Request{l.worker: {{ID: "call_q", Kind: surface.WaitingQuestion, Tool: surface.CodexQuestionTool, Questions: []surface.Question{{Question: tokenQuestion, Secret: &yes}}}}}
	l.laptop.fake.mu.Unlock()
	worker, err := l.laptop.reg.Session(l.worker)
	if err != nil {
		t.Fatal(err)
	}
	l.laptop.daemon.syncWaits(*worker, &surface.Waiting{Kind: surface.WaitingQuestion, ID: "call_q", Answerable: true})
	l.laptop.daemon.background.wait()
	open, err := l.laptop.reg.OpenPermissionAsks(l.worker)
	if err != nil || len(open) != 1 || open[0].RoutedTo != registry.AskToPerson {
		t.Fatalf("open=%+v err=%v, want it with the person first", open, err)
	}
	if _, err := l.laptop.reg.RouteAsk(open[0].ID, "vps-a", registry.AskPassedOn, time.Now()); err != nil {
		t.Fatal(err)
	}
	lead, err := l.vps.reg.Session("vps-a")
	if err != nil {
		t.Fatal(err)
	}
	client := mcpSession(t, mcpServer(t, l.vps.daemon), issueMCPToken(t, l.vps.daemon, *lead))
	answer := map[string]any{"requestId": open[0].ID, "sessionId": l.workerQ, "answers": map[string]any{tokenQuestion: fakeSecret}, "clientRequestId": "lead-token"}
	first, refused := callMCP(t, client, "agenthail_answer", answer)
	if refused {
		t.Fatalf("the lead was refused: %v", first)
	}
	if again, refused := callMCP(t, client, "agenthail_answer", answer); refused || fmt.Sprint(again) != fmt.Sprint(first) {
		t.Fatalf("a retry answered %v, want %v", again, first)
	}
	answer["answers"] = map[string]any{tokenQuestion: "another"}
	if out, refused := callMCP(t, client, "agenthail_answer", answer); !refused {
		t.Fatalf("the same id with another answer was taken: %v", out)
	}
	l.laptop.fake.mu.Lock()
	got := l.laptop.fake.answered[l.worker+"/call_q"].Answers[tokenQuestion]
	l.laptop.fake.mu.Unlock()
	if got != fakeSecret {
		t.Fatal("the lead's answer did not reach the session")
	}
	for name, node := range map[string]*federationNode{"lead's": l.vps, "worker's": l.laptop} {
		if places := registryPlacesHolding(t, node.reg, fakeSecret); len(places) > 0 {
			t.Errorf("the %s host holds the secret answer in %v", name, places)
		}
	}
}
