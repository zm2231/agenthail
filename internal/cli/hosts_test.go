package cli

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/daemonctl"
	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/sessionstream"
	"github.com/zm2231/agenthail/internal/surface"
)

const vpsHostID = "h0123456789ab"

type fakeDaemonAPI struct {
	mu        sync.Mutex
	matches   map[string][]remoteTarget
	actions   []map[string]any
	keys      []string
	response  string
	responses map[string]string
	statuses  map[string]int
	gets      []string
	snapshot  string
	apply     func(action map[string]any)
}

func (f *fakeDaemonAPI) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	f.mu.Lock()
	defer f.mu.Unlock()
	w.Header().Set("Content-Type", "application/json")
	switch r.URL.Path {
	case "/api/v1/resolve":
		if r.URL.Query().Get("scope") != "remote" {
			http.Error(w, `{"error":{"code":"bad","message":"remote scope expected"}}`, http.StatusBadRequest)
			return
		}
		matches := f.matches[r.URL.Query().Get("target")]
		if matches == nil {
			matches = []remoteTarget{}
		}
		_ = json.NewEncoder(w).Encode(map[string]any{"matches": matches})
	case "/api/v1/actions":
		body, _ := io.ReadAll(r.Body)
		var action map[string]any
		_ = json.Unmarshal(body, &action)
		f.actions = append(f.actions, action)
		f.keys = append(f.keys, r.Header.Get("Idempotency-Key"))
		if f.apply != nil {
			f.apply(action)
		}
		if response, found := f.responses[action["action"].(string)]; found {
			if status := f.statuses[action["action"].(string)]; status != 0 {
				w.WriteHeader(status)
			}
			_, _ = io.WriteString(w, response)
			return
		}
		_, _ = io.WriteString(w, f.response)
	case "/api/v1/snapshot":
		_, _ = io.WriteString(w, f.snapshot)
	case "/api/v1/session-metadata":
		f.gets = append(f.gets, r.URL.RequestURI())
		_, _ = io.WriteString(w, `{"sessionId":"`+r.URL.Query().Get("id")+`","model":"gpt-remote","goal":{"objective":"ship the remote picker","status":"active"}}`)
	case "/api/v1/history":
		f.gets = append(f.gets, r.URL.RequestURI())
		_, _ = io.WriteString(w, `{"items":[{"id":5,"createdAt":"2026-10-19T10:01:00Z","kind":"delivered","target":"@builder","message":"/compact","evidence":"delivered","operation":"compact"},{"id":4,"createdAt":"2026-10-19T10:00:00Z","kind":"delivered","target":"@builder","message":"synthetic history line","evidence":"delivered","operation":"message"}],"hasMore":false}`)
	case "/api/v1/hosts":
		body, _ := io.ReadAll(r.Body)
		var request map[string]any
		_ = json.Unmarshal(body, &request)
		request["method"] = r.Method
		f.actions = append(f.actions, request)
		_, _ = io.WriteString(w, `{"host":{"id":"`+vpsHostID+`","name":"vps","address":"100.64.0.2","state":"connecting"}}`)
	default:
		http.NotFound(w, r)
	}
}

func (f *fakeDaemonAPI) recorded() ([]map[string]any, []string) {
	f.mu.Lock()
	defer f.mu.Unlock()
	return append([]map[string]any{}, f.actions...), append([]string{}, f.keys...)
}

var vpsBuilder = remoteTarget{ID: hosts.Qualify(vpsHostID, "remote-1"), Surface: surface.KindCodex, Name: "remote work", Alias: "builder", Host: hostRef{ID: vpsHostID, Name: "vps", State: "connected"}, Exact: true}

func federatedCLIFixture(t *testing.T, daemonRunning bool) (*App, *registry.Registry, *cliSurface, *fakeDaemonAPI) {
	t.Helper()
	fake := &cliSurface{kind: surface.KindCodex, sessions: map[string]surface.Session{}, caps: surface.Capabilities{Send: true, Steer: true, Interrupt: true, Compact: true, Stream: true, Reply: true}}
	app, reg := cliFixture(t, fake)
	if _, err := reg.AddHost(registry.PairedHost{ID: vpsHostID, Name: "vps", Endpoint: "https://vps.example.ts.net", Address: "100.64.0.2", Token: "ahd_synthetic"}); err != nil {
		t.Fatal(err)
	}
	projection := `{"id":"` + vpsBuilder.ID + `","surface":"codex","name":"remote work","alias":"builder","host":{"id":"` + vpsHostID + `","name":"vps","state":"unreachable"}}`
	if _, _, err := reg.ApplyHostCatalogRow(vpsHostID, registry.HostCatalogRow{Session: surface.Session{ID: "remote-1", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Name: "remote work", Cwd: "/home/remote/src"}, EntityID: vpsBuilder.ID, Projection: json.RawMessage(projection), UnavailableReason: "host vps is unreachable"}); err != nil {
		t.Fatal(err)
	}
	api := &fakeDaemonAPI{matches: map[string][]remoteTarget{"@builder": {vpsBuilder}, "builder": {vpsBuilder}}, response: `{"ok":true,"result":{"evidence":"delivered","status":"sent","sessionId":"` + vpsBuilder.ID + `","turnId":"turn-7"}}`}
	server := httptest.NewServer(api)
	t.Cleanup(server.Close)
	app.catalogDaemonRunning = func() bool { return daemonRunning }
	app.daemonAPIOverride = func() (*daemonAPIClient, error) {
		return &daemonAPIClient{baseURL: server.URL, token: "dashboard-synthetic", httpClient: server.Client()}, nil
	}
	return app, reg, fake, api
}

func TestHostQualifiedSendRoutesThroughDaemon(t *testing.T) {
	app, _, fake, api := federatedCLIFixture(t, true)
	output, err := captureStdout(t, func() error { return app.Run([]string{"send", "vps::@builder", "hello vps"}) })
	if err != nil || !strings.Contains(output, "sent to vps::@builder (turn turn-7)") {
		t.Fatalf("output=%q err=%v", output, err)
	}
	actions, keys := api.recorded()
	if len(actions) != 1 || actions[0]["action"] != "send" || actions[0]["sessionId"] != vpsBuilder.ID || actions[0]["message"] != "hello vps" {
		t.Fatalf("actions=%v", actions)
	}
	if _, hasSource := actions[0]["sourceSessionId"]; hasSource {
		t.Fatalf("remote send carried a local source session: %v", actions[0])
	}
	if !strings.HasPrefix(keys[0], "cli-") {
		t.Fatalf("idempotency key=%q", keys[0])
	}
	if len(fake.sent) != 0 {
		t.Fatalf("local surface received %v", fake.sent)
	}
}

func TestTargetOnTwoHostsIsAmbiguous(t *testing.T) {
	app, reg, fake, api := federatedCLIFixture(t, true)
	fake.sessions["local-1"] = surface.Session{ID: "local-1", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Name: "local work"}
	if err := reg.RecordObservedSession(fake.sessions["local-1"]); err != nil {
		t.Fatal(err)
	}
	if err := reg.SetAlias("builder", "local-1"); err != nil {
		t.Fatal(err)
	}
	identity, err := reg.HostIdentity()
	if err != nil {
		t.Fatal(err)
	}
	err = app.Run([]string{"send", "@builder", "which one"})
	if err == nil || !strings.Contains(err.Error(), "ambiguous") || !strings.Contains(err.Error(), "vps::@builder") || !strings.Contains(err.Error(), identity.Name+"::@builder") {
		t.Fatalf("err=%v", err)
	}
	if actions, _ := api.recorded(); len(actions) != 0 || len(fake.sent) != 0 {
		t.Fatalf("ambiguous target delivered: actions=%v local=%v", actions, fake.sent)
	}
	output, err := captureStdout(t, func() error { return app.Run([]string{"send", identity.Name + "::@builder", "the local one"}) })
	if err != nil || len(fake.sent) != 1 {
		t.Fatalf("local-qualified send output=%q err=%v sent=%v", output, err, fake.sent)
	}
}

func TestRemoteOnlyTargetSteersAndInterruptsThroughDaemon(t *testing.T) {
	app, _, _, api := federatedCLIFixture(t, true)
	if output, err := captureStdout(t, func() error { return app.Run([]string{"steer", "builder", "turn left"}) }); err != nil || !strings.Contains(output, "Sent to vps::@builder.") {
		t.Fatalf("steer output=%q err=%v", output, err)
	}
	if err := app.Run([]string{"interrupt", "vps::builder"}); err != nil {
		t.Fatal(err)
	}
	actions, _ := api.recorded()
	if len(actions) != 2 || actions[0]["action"] != "steer" || actions[0]["message"] != "turn left" || actions[1]["action"] != "interrupt" || actions[1]["sessionId"] != vpsBuilder.ID {
		t.Fatalf("actions=%v", actions)
	}
}

func TestHeldRemoteSendReportsQueuedNotSent(t *testing.T) {
	app, _, _, api := federatedCLIFixture(t, true)
	api.response = `{"ok":true,"result":{"evidence":"queued","status":"queued","sessionId":"` + vpsBuilder.ID + `","queueId":3,"detail":"host vps is unreachable; queued until it reconnects"}}`
	output, err := captureStdout(t, func() error { return app.Run([]string{"send", "vps::@builder", "later"}) })
	if err != nil || !strings.Contains(output, "queued for vps::@builder: host vps is unreachable") || strings.Contains(output, "sent to") {
		t.Fatalf("output=%q err=%v", output, err)
	}
	api.response = `{"ok":true,"status":"submitted"}`
	output, err = captureStdout(t, func() error { return app.Run([]string{"send", "vps::@builder", "pending"}) })
	if err != nil || !strings.Contains(output, "delivery submitted to vps::@builder") || strings.Contains(output, "sent to") {
		t.Fatalf("pending replay output=%q err=%v", output, err)
	}
	if err := app.Run([]string{"send", "vps::@builder", "now", "--no-queue"}); err == nil || !strings.Contains(err.Error(), "--no-queue") {
		t.Fatalf("--no-queue err=%v", err)
	}
}

func TestChannelsAndRelaysReachARemoteSession(t *testing.T) {
	app, _, _, api := federatedCLIFixture(t, true)
	if _, err := app.Registry.CreateChannel("ops"); err != nil {
		t.Fatal(err)
	}
	if output, err := captureStdout(t, func() error { return app.Run([]string{"channel", "add", "ops", "vps::@builder"}) }); err != nil || !strings.Contains(output, "vps::@builder") {
		t.Fatalf("channel add output=%q err=%v", output, err)
	}
	t.Setenv("CLAUDE_CODE_SESSION_ID", "")
	api.responses = map[string]string{"channel-send": `{"ok":true,"target":{"name":"ops","channel":"ops"},"sent":0,"queued":1,"submitted":0,"failed":0,"recipients":[{"sessionId":"` + vpsBuilder.ID + `","hostId":"` + vpsHostID + `","outcome":"queued","detail":"held for its host"}]}`}
	if output, err := captureStdout(t, func() error { return app.Run([]string{"channel", "send", "ops", "status?"}) }); err != nil || !strings.Contains(output, "[QUEUE] vps::@builder: held for its host") {
		t.Fatalf("channel send output=%q err=%v", output, err)
	}
	api.responses = nil
	if output, err := captureStdout(t, func() error { return app.Run([]string{"relay", "add", "vps::@builder", "vps::@builder", "done"}) }); err != nil || !strings.Contains(output, "relay on host vps") {
		t.Fatalf("relay add output=%q err=%v", output, err)
	}
	actions, _ := api.recorded()
	if len(actions) != 3 || actions[0]["action"] != "channel-add" || actions[0]["targetId"] != "remote-1" || actions[1]["action"] != "channel-send" || actions[2]["action"] != "relay-add" || actions[2]["fromId"] != vpsBuilder.ID || actions[2]["pattern"] != "done" {
		t.Fatalf("actions=%v", actions)
	}
	if err := app.Run([]string{"send", "nowhere::x", "hi"}); err == nil || !strings.Contains(err.Error(), `no paired host is named "nowhere"`) {
		t.Fatalf("unknown host err=%v", err)
	}
}

func TestRemoteSessionCommandsRouteThroughDaemon(t *testing.T) {
	app, _, fake, api := federatedCLIFixture(t, true)
	api.responses = map[string]string{
		"compact":                  `{"ok":true,"result":{"evidence":"delivered","status":"sent"}}`,
		"model":                    `{"ok":true,"result":{"sessionId":"remote-builder","action":"model","evidence":"delivered","source":"codex","output":"gpt-next"}}`,
		"session-fork":             `{"ok":true,"result":{"session":{"id":"` + hosts.Qualify(vpsHostID, "fork-1") + `","surface":"codex"}}}`,
		"native-queue":             `{"ok":true,"result":{"items":[]}}`,
		"session-lifecycle-status": `{"ok":true,"result":{"state":"running"}}`,
		"alias":                    `{"ok":true,"alias":"builder2"}`,
		"goal-set":                 `{"ok":true,"result":null}`,
		"goal-budget":              `{"ok":true,"result":null}`,
	}
	run := func(args ...string) string {
		t.Helper()
		output, err := captureStdout(t, func() error { return app.Run(args) })
		if err != nil {
			t.Fatalf("%v: err=%v", args, err)
		}
		return output
	}
	if output := run("compact", "vps::@builder"); !strings.Contains(output, "compacted vps::@builder") {
		t.Fatalf("compact output=%q", output)
	}
	if output := run("model", "vps::@builder"); strings.TrimSpace(output) != "gpt-remote" {
		t.Fatalf("model read output=%q", output)
	}
	if output := run("model", "vps::@builder", "gpt-next"); !strings.Contains(output, "model delivered") || !strings.HasSuffix(strings.TrimSpace(output), "gpt-next") {
		t.Fatalf("model set output=%q", output)
	}
	if output := run("goal", "vps::@builder"); !strings.Contains(output, "ship the remote picker") {
		t.Fatalf("goal read output=%q", output)
	}
	run("goal", "vps::@builder", "set", "finish", "it")
	run("goal", "vps::@builder", "budget", "clear")
	if output := run("identify", "vps::@builder", "builder2"); !strings.Contains(output, "vps::@builder2") {
		t.Fatalf("identify output=%q", output)
	}
	if err := app.Registry.RecordObservedSession(surface.Session{ID: "local-1", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexAppServer}); err != nil {
		t.Fatal(err)
	}
	run("thread", "fork", "vps::@builder", "--model", "gpt-next", "--alias", "branch", "--from", "local-1")
	run("thread", "queue", "vps::@builder", "list")
	if output := run("thread", "status", "vps::@builder"); !strings.Contains(output, "running") {
		t.Fatalf("status output=%q", output)
	}
	if output := run("queue", "vps::@builder", "when", "idle"); !strings.Contains(output, "sent to vps::@builder") {
		t.Fatalf("queue output=%q", output)
	}
	if output := run("history", "vps::@builder", "150"); !strings.Contains(output, "vps::@builder synthetic history line") || !strings.Contains(output, "vps::@builder operation=compact /compact") {
		t.Fatalf("history output=%q", output)
	}
	if _, err := app.Registry.QueueCompact("local-1"); err != nil {
		t.Fatal(err)
	}
	if output := run("history"); !strings.Contains(output, "local-1 operation=compact ") {
		t.Fatalf("local history output=%q", output)
	}
	run("thread", "stop", "vps::@builder")
	run("thread", "resume", "vps::@builder")
	run("thread", "logs", "vps::@builder")
	actions, _ := api.recorded()
	want := []string{"compact", "model", "goal-set", "goal-budget", "alias", "session-fork", "native-queue", "session-lifecycle-status", "send", "session-lifecycle-stop", "session-lifecycle-resume", "session-lifecycle-logs"}
	if len(actions) != len(want) {
		t.Fatalf("actions=%v", actions)
	}
	for index, name := range want {
		if actions[index]["action"] != name {
			t.Fatalf("action %d=%v want %s", index, actions[index], name)
		}
	}
	for index, action := range actions {
		if action["sessionId"] != vpsBuilder.ID {
			t.Fatalf("action %d sessionId=%v", index, action["sessionId"])
		}
	}
	if actions[1]["model"] != "gpt-next" || actions[2]["message"] != "finish it" || actions[3]["message"] != "" || actions[4]["alias"] != "builder2" || actions[5]["alias"] != "branch" {
		t.Fatalf("payloads=%v", actions)
	}
	if fork, _ := actions[5]["fork"].(map[string]any); fork["model"] != "gpt-next" || actions[5]["sourceSessionId"] != "local-1" {
		t.Fatalf("fork payload=%v", actions[5])
	}
	if queue, _ := actions[6]["nativeQueue"].(map[string]any); queue["queueAction"] != "list" {
		t.Fatalf("native queue payload=%v", actions[6])
	}
	if actions[8]["busyDelivery"] != "queue" || actions[8]["message"] != "when idle" {
		t.Fatalf("queue payload=%v", actions[8])
	}
	if len(api.gets) != 3 || !strings.Contains(api.gets[2], "/api/v1/history?") || !strings.Contains(api.gets[2], "limit=150") {
		t.Fatalf("gets=%v", api.gets)
	}
	if len(fake.sent) != 0 {
		t.Fatalf("local surface received %v", fake.sent)
	}
}

func TestHeldSendForRemoteSessionIsLocalQueueData(t *testing.T) {
	app, reg, _, api := federatedCLIFixture(t, true)
	id, err := reg.QueueHostDelivery("remote-1", "held for vps", "cli-synthetic", []byte(`{"action":"send"}`), false, "", 0)
	if err != nil {
		t.Fatal(err)
	}
	output, err := captureStdout(t, func() error { return app.Run([]string{"queue", "list", "--target", "vps::@builder"}) })
	if err != nil || !strings.Contains(output, "held for vps") {
		t.Fatalf("list output=%q err=%v", output, err)
	}
	output, err = captureStdout(t, func() error { return app.Run([]string{"queue", "clear", "vps::@builder"}) })
	if err != nil || !strings.Contains(output, "canceled 1 queued message(s)") {
		t.Fatalf("clear output=%q err=%v id=%d", output, err, id)
	}
	if actions, _ := api.recorded(); len(actions) != 0 {
		t.Fatalf("actions=%v", actions)
	}
}

func TestStoppedDaemonStillRefusesAmbiguityFromMirror(t *testing.T) {
	app, reg, fake, _ := federatedCLIFixture(t, false)
	fake.sessions["local-1"] = surface.Session{ID: "local-1", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Name: "local work"}
	if err := reg.RecordObservedSession(fake.sessions["local-1"]); err != nil {
		t.Fatal(err)
	}
	if err := reg.SetAlias("builder", "local-1"); err != nil {
		t.Fatal(err)
	}
	if err := app.Run([]string{"send", "@builder", "which one", "--no-queue"}); err == nil || !strings.Contains(err.Error(), "ambiguous") {
		t.Fatalf("err=%v", err)
	}
	if err := app.Run([]string{"send", "vps::builder", "hi"}); err == nil || !strings.Contains(err.Error(), "daemon, which is not running") {
		t.Fatalf("err=%v", err)
	}
	if len(fake.sent) != 0 {
		t.Fatalf("sent=%v", fake.sent)
	}
}

func TestThreadCreateOnHostKeepsRemoteCwd(t *testing.T) {
	app, _, _, api := federatedCLIFixture(t, true)
	api.response = `{"ok":true,"session":{"id":"` + hosts.Qualify(vpsHostID, "new-1") + `","surface":"codex","cwd":"/home/remote/src/x"},"result":{"uuid":"turn-9","accepted":true}}`
	output, err := captureStdout(t, func() error {
		return app.Run([]string{"thread", "create", "codex", "start there", "--host", "vps", "--cwd", "~/src/x"})
	})
	if err != nil || !strings.Contains(output, "created vps::codex/new-1 in /home/remote/src/x and started turn turn-9") {
		t.Fatalf("output=%q err=%v", output, err)
	}
	actions, _ := api.recorded()
	if len(actions) != 1 || actions[0]["action"] != "session-create" || actions[0]["host"] != "vps" || actions[0]["cwd"] != "~/src/x" || actions[0]["surface"] != "codex" {
		t.Fatalf("actions=%v", actions)
	}
}

func TestHostsAddPassesAddressAndName(t *testing.T) {
	app, _, _, api := federatedCLIFixture(t, true)
	link := "agenthail://pair?endpoint=https%3A%2F%2Fvps.example.ts.net%3A7498&secret=synthetic"
	output, err := captureStdout(t, func() error {
		return app.Run([]string{"hosts", "add", link, "--address", "100.64.0.2", "--name", "vps"})
	})
	if err != nil || !strings.Contains(output, "paired vps ("+vpsHostID+") at 100.64.0.2") {
		t.Fatalf("output=%q err=%v", output, err)
	}
	actions, _ := api.recorded()
	if len(actions) != 1 || actions[0]["method"] != http.MethodPost || actions[0]["pairingUrl"] != link || actions[0]["address"] != "100.64.0.2" || actions[0]["name"] != "vps" {
		t.Fatalf("requests=%v", actions)
	}
}

func TestHostFlagsStayScopedToTheirCommands(t *testing.T) {
	for _, flag := range []string{"--address", "--name", "--host"} {
		err := (&App{}).Run([]string{"dashboard", "status", flag, "100.64.0.2"})
		if err == nil || !strings.Contains(err.Error(), "unknown flag") {
			t.Fatalf("dashboard %s err=%v", flag, err)
		}
	}
}

// A local session that exited under a name a paired host's session answers to
// does not hide that session; qualified to this host, the name says how to
// reach the exited one.
func TestAnExitedLocalNameLeavesAPairedHostsMatch(t *testing.T) {
	app, reg, fake, api := federatedCLIFixture(t, true)
	fake.resolveErr = surface.ErrSessionNotFound
	if err := reg.RecordObservedSession(surface.Session{ID: "local-exited", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Name: "builder"}); err != nil {
		t.Fatal(err)
	}
	output, err := captureStdout(t, func() error { return app.Run([]string{"send", "builder", "to vps"}) })
	if err != nil || !strings.Contains(output, "sent to vps::@builder") {
		t.Fatalf("output=%q err=%v", output, err)
	}
	if actions, _ := api.recorded(); len(actions) != 1 || actions[0]["sessionId"] != vpsBuilder.ID {
		t.Fatalf("actions=%v", actions)
	}
	identity, err := reg.HostIdentity()
	if err != nil {
		t.Fatal(err)
	}
	err = app.Run([]string{"send", identity.Name + "::builder", "to the exited one"})
	if err == nil || !strings.Contains(err.Error(), "local-exited") || !strings.Contains(err.Error(), "a name does not resume") {
		t.Fatalf("err=%v", err)
	}
	if len(fake.sent) != 0 {
		t.Fatalf("local surface received %v", fake.sent)
	}
}

func TestSendReachesTheSessionNamedInAPeerMessagesFromSession(t *testing.T) {
	app, reg, fake, api := federatedCLIFixture(t, true)
	fake.sessions["local-1"] = surface.Session{ID: "local-1", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Name: "local work"}
	if err := reg.RecordObservedSession(fake.sessions["local-1"]); err != nil {
		t.Fatal(err)
	}
	api.matches["remote-1"] = []remoteTarget{vpsBuilder}
	if _, err := captureStdout(t, func() error {
		return app.Run([]string{"send", surface.PeerUUID(surface.KindCodex, "local-1"), "to the local one"})
	}); err != nil || len(fake.sent) != 1 {
		t.Fatalf("local from-session send err=%v sent=%v", err, fake.sent)
	}
	if _, err := captureStdout(t, func() error {
		return app.Run([]string{"send", surface.PeerUUID(surface.KindCodex, "remote-1"), "to the remote one"})
	}); err != nil {
		t.Fatal(err)
	}
	actions, _ := api.recorded()
	if len(actions) != 1 || actions[0]["sessionId"] != vpsBuilder.ID || actions[0]["message"] != "to the remote one" {
		t.Fatalf("actions=%v", actions)
	}
}

func TestAnAgentPinningAPairedHostsSessionNamesItselfSoThatHostCanTellItStartedIt(t *testing.T) {
	app, reg, _, api := federatedCLIFixture(t, true)
	if err := reg.RecordObservedSession(surface.Session{ID: "lead", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusIdle}); err != nil {
		t.Fatal(err)
	}
	t.Setenv("AGENTHAIL_SESSION_ID", "lead")
	var notices []daemonapi.ScopeRequest
	app.scopeOverride = func(request daemonapi.ScopeRequest) (*daemonapi.ScopeReply, error) {
		if request.Action == "notice" {
			notices = append(notices, request)
			return &daemonapi.ScopeReply{}, nil
		}
		return &daemonapi.ScopeReply{TargetID: vpsBuilder.ID, ScopeProjectID: "repo:github.com/example/widget", ScopeRank: "edits", ScopeOverseen: "notify", ScopeControl: "notify", Notice: "told-once-it-ran"}, nil
	}
	api.response = `{"ok":true,"result":{"ok":true},"controlDecision":"notify"}`
	if _, err := captureStdout(t, func() error { return app.Run([]string{"thread", "pin", "vps::@builder"}) }); err != nil {
		t.Fatal(err)
	}
	actions, _ := api.recorded()
	if len(actions) != 1 || actions[0]["action"] != "session-pin" || actions[0]["sourceSessionId"] != "lead" || actions[0]["scopeOverseen"] != "notify" {
		t.Fatalf("actions=%v, want the pin to name its caller with both decisions", actions)
	}
	if len(notices) != 1 || notices[0].Ran != "session-pin" || notices[0].ControlDecision != "notify" {
		t.Fatalf("notices=%+v, want one naming the pin and the decision the paired host applied", notices)
	}
}

func TestAnAgentPinningASessionOnThisHostNamesThePinInItsNoticeAndAddsNoLimits(t *testing.T) {
	app, reg, fake, api := federatedCLIFixture(t, true)
	for _, id := range []string{"lead", "worker"} {
		session := surface.Session{ID: id, Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusIdle}
		fake.sessions[id] = session
		if err := reg.RecordObservedSession(session); err != nil {
			t.Fatal(err)
		}
	}
	t.Setenv("AGENTHAIL_SESSION_ID", "lead")
	var notices []daemonapi.ScopeRequest
	app.scopeOverride = func(request daemonapi.ScopeRequest) (*daemonapi.ScopeReply, error) {
		if request.Action == "notice" {
			notices = append(notices, request)
			return &daemonapi.ScopeReply{}, nil
		}
		return &daemonapi.ScopeReply{TargetID: "worker", Notice: "told-once-it-ran"}, nil
	}
	api.response = `{"ok":true,"result":{"ok":true}}`
	if _, err := captureStdout(t, func() error { return app.Run([]string{"thread", "pin", "worker"}) }); err != nil {
		t.Fatal(err)
	}
	actions, _ := api.recorded()
	if len(actions) != 1 || actions[0]["sessionId"] != "worker" || actions[0]["scopeProjectId"] != nil || actions[0]["sourceSessionId"] != nil {
		t.Fatalf("actions=%v, want a local pin with no forwarded limits", actions)
	}
	if len(notices) != 1 || notices[0].Ran != "session-pin" || notices[0].ControlDecision != "" {
		t.Fatalf("notices=%+v, want one naming the pin", notices)
	}
}

func TestAnAgentsControlOfAPairedHostsSessionCarriesTheLimitsItsScopeCheckNamed(t *testing.T) {
	app, reg, _, api := federatedCLIFixture(t, true)
	if err := reg.RecordObservedSession(surface.Session{ID: "lead", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusIdle}); err != nil {
		t.Fatal(err)
	}
	t.Setenv("AGENTHAIL_SESSION_ID", "lead")
	var notices []daemonapi.ScopeRequest
	app.scopeOverride = func(request daemonapi.ScopeRequest) (*daemonapi.ScopeReply, error) {
		if request.Action == "notice" {
			notices = append(notices, request)
			return &daemonapi.ScopeReply{}, nil
		}
		return &daemonapi.ScopeReply{TargetID: vpsBuilder.ID, ScopeProjectID: "repo:github.com/example/widget", ScopeRank: "edits", Notice: "told-once-it-ran"}, nil
	}
	sent := api.response
	api.response = `{"ok":true,"result":{"evidence":"delivered","status":"sent","sessionId":"` + vpsBuilder.ID + `"}}`
	if _, err := captureStdout(t, func() error { return app.Run([]string{"steer", "vps::@builder", "turn left"}) }); err != nil {
		t.Fatal(err)
	}
	api.response = sent
	if err := app.Run([]string{"interrupt", "vps::@builder"}); err != nil {
		t.Fatal(err)
	}
	if _, err := captureStdout(t, func() error { return app.Run([]string{"goal", "vps::@builder", "set", "finish", "it"}) }); err != nil {
		t.Fatal(err)
	}
	if len(notices) != 3 {
		t.Fatalf("notices=%+v, want one for each action", notices)
	}
	for i, ran := range []string{"steer", "interrupt", "goal-set"} {
		if notices[i].Ran != ran {
			t.Fatalf("notice %d ran %q, want %q", i, notices[i].Ran, ran)
		}
	}
	actions, _ := api.recorded()
	if len(actions) != 3 {
		t.Fatalf("actions=%v", actions)
	}
	for _, action := range actions {
		if action["scopeProjectId"] != "repo:github.com/example/widget" || action["scopeRank"] != "edits" {
			t.Fatalf("%v went to the paired host without the limits its owner checks", action)
		}
	}
}

func TestARemoteSendOrQueueClaudeDroppedIsNotReportedSent(t *testing.T) {
	app, _, _, api := federatedCLIFixture(t, true)
	failed := func(detail string) string {
		data, _ := json.Marshal(map[string]any{"ok": true, "result": map[string]any{"evidence": "failed", "status": "failed", "sessionId": vpsBuilder.ID, "detail": detail}})
		return string(data)
	}
	for _, command := range []string{"send", "queue"} {
		api.response = failed(registry.PeerRepeatFailure)
		output, err := captureStdout(t, func() error { return app.Run([]string{command, "vps::@builder", "again"}) })
		if err != nil || !strings.Contains(output, registry.PeerRepeatFailure) || strings.Contains(output, "sent to") {
			t.Fatalf("%s repeat output=%q err=%v, want the repeat note and success", command, output, err)
		}
		reason := registry.PeerGuardDroppedReason("rate-limited")
		api.response = failed(reason)
		output, err = captureStdout(t, func() error { return app.Run([]string{command, "vps::@builder", "burst"}) })
		if err == nil || !strings.Contains(err.Error(), reason) || strings.Contains(output, "sent to") {
			t.Fatalf("%s drop output=%q err=%v, want the drop as an error", command, output, err)
		}
	}
}

func TestAReplySendToATerminalClaudeOnAnotherHostIsDecidedByTheHostThatRunsIt(t *testing.T) {
	app, reg, _, api := federatedCLIFixture(t, true)
	claude := remoteTarget{ID: hosts.Qualify(vpsHostID, "remote-claude"), Surface: surface.KindClaude, Name: "remote terminal", Alias: "terminal", Host: vpsBuilder.Host, Exact: true}
	api.matches["@terminal"] = []remoteTarget{claude}
	if _, _, err := reg.ApplyHostCatalogRow(vpsHostID, registry.HostCatalogRow{Session: surface.Session{ID: "remote-claude", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Transport: "uds", Name: "remote terminal"}, EntityID: claude.ID, Projection: json.RawMessage(`{"id":"` + claude.ID + `","surface":"claude","name":"remote terminal","alias":"terminal"}`)}); err != nil {
		t.Fatal(err)
	}
	api.response = `{"ok":true,"result":{"evidence":"delivered","status":"sent","sessionId":"` + claude.ID + `","turnId":"turn-7"}}`
	app.daemonSessionPageReader = func() (sessionPageReader, error) { return testSessionPageReader{}, nil }
	app.daemonSessionStreamReader = func() (sessionStreamReader, error) {
		return openSessionStream{events: []sessionstream.Event{
			{Seq: 1, ItemID: "prompt", Version: 1, Kind: "message", Role: "user", TurnID: "turn-7", TurnStart: true, Body: "from my terminal"},
			{Seq: 2, ItemID: "answer", Version: 1, Kind: "text", Role: "assistant", TurnID: "turn-7", Body: "the answer"},
			{Seq: 3, ItemID: "done", Kind: "done", TurnID: "turn-7"},
		}}, nil
	}
	output, err := captureStdout(t, func() error { return app.Run([]string{"send", "vps::@terminal", "from my terminal", "--reply"}) })
	if err != nil || !strings.Contains(output, "the answer") {
		t.Fatalf("output=%q err=%v, want the person's turn followed to its reply", output, err)
	}
	actions, _ := api.recorded()
	if len(actions) != 1 || actions[0]["author"] != string(surface.AuthorPerson) {
		t.Fatalf("actions=%v, want the person's message forwarded", actions)
	}

	api.response = `{"ok":true,"result":{"evidence":"transport_accepted","status":"sent","sessionId":"` + claude.ID + `","turnId":"msg-9"}}`
	output, err = captureStdout(t, func() error {
		return app.Run([]string{"send", "vps::@terminal", "over its socket", "--reply", "--timeout", "5s"})
	})
	if err != nil || !strings.Contains(output, "sent to vps::@terminal") {
		t.Fatalf("output=%q err=%v, want the send reported without following a turn the socket never names", output, err)
	}

	api.response = `{"ok":true,"result":{"evidence":"delivered","status":"sent","sessionId":"` + claude.ID + `","turnId":"turn-8"}}`
	app.daemonSessionPageReader = func() (sessionPageReader, error) { return unreadableSessionPages{}, nil }
	output, err = captureStdout(t, func() error {
		return app.Run([]string{"send", "vps::@terminal", "before its transcript", "--stream", "--timeout", "5s"})
	})
	if actions, _ := api.recorded(); err != nil || !strings.Contains(output, "sent to vps::@terminal") || len(actions) != 3 || actions[2]["message"] != "before its transcript" {
		t.Fatalf("output=%q err=%v actions=%v, want a session too new to stream still sent the person's message", output, err, actions)
	}

	if err := reg.RecordObservedSession(surface.Session{ID: "worker", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexAppServer}); err != nil {
		t.Fatal(err)
	}
	app.scopeOverride = func(daemonapi.ScopeRequest) (*daemonapi.ScopeReply, error) { return &daemonapi.ScopeReply{}, nil }
	t.Setenv("AGENTHAIL_SESSION_ID", "worker")
	if err := app.Run([]string{"send", "vps::@terminal", "from an agent", "--reply", "--timeout", "5s"}); !errors.Is(err, errTerminalPeerTurns) {
		t.Fatalf("err=%v, want an agent's reply send refused before sending", err)
	}
	if actions, _ := api.recorded(); len(actions) != 3 {
		t.Fatalf("actions=%v, want nothing forwarded for the agent", actions)
	}
}

type unreadableSessionPages struct{}

func (unreadableSessionPages) ReadSession(context.Context, *surface.Session, surface.SessionReadRequest) (*surface.SessionReadResult, error) {
	return nil, errors.New("this Claude session has no transcript yet")
}

func TestAHostInviteTheDaemonAsksThePersonForPrintsNoLink(t *testing.T) {
	shortHome(t)
	var invites int
	serveLocalSocket(t, http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodPost || r.URL.Path != "/api/v1/pairings" {
			w.WriteHeader(http.StatusNotFound)
			return
		}
		invites++
		w.WriteHeader(http.StatusAccepted)
		_ = json.NewEncoder(w).Encode(map[string]string{"askId": "ask-0123456789ab", "description": "Create a link that pairs another host with this one"})
	}))
	app := &App{catalogDaemonRunning: func() bool { return true }}
	output, err := captureStdout(t, func() error { return app.Run([]string{"hosts", "invite"}) })
	if err != nil || invites != 1 {
		t.Fatalf("hosts invite = %v after %d invites\n%s", err, invites, output)
	}
	if !strings.Contains(output, "Asked the person to allow this (ask-0123456789ab)") || strings.Contains(output, "agenthail hosts add") {
		t.Fatalf("hosts invite printed %q, want the ask and no link", output)
	}
}

func TestAHostInviteFromOutsideEverySessionWaitsForThePersonAndPrintsTheLink(t *testing.T) {
	shortHome(t)
	poll := answerPoll
	answerPoll = 10 * time.Millisecond
	t.Cleanup(func() { answerPoll = poll })
	var reads atomic.Int32
	serveLocalSocket(t, http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/pairings":
			w.WriteHeader(http.StatusAccepted)
			_ = json.NewEncoder(w).Encode(map[string]string{"askId": "ask-0123456789ab", "description": "Create a link that pairs another host with this one", "code": "4821", "claim": "secret-claim"})
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/approvals" && r.URL.Query().Get("claim") == "secret-claim":
			status := map[bool]string{true: "pending", false: "ran"}[reads.Add(1) < 3]
			_ = json.NewEncoder(w).Encode(map[string]string{"status": status, "result": "agenthail://pair?secret=abc (works until 3:04PM)"})
		default:
			w.WriteHeader(http.StatusNotFound)
		}
	}))
	app := &App{catalogDaemonRunning: func() bool { return true }}
	var output string
	stderr, err := captureStderr(t, func() error {
		var err error
		output, err = captureStdout(t, func() error { return app.Run([]string{"hosts", "invite"}) })
		return err
	})
	if err != nil {
		t.Fatalf("hosts invite = %v", err)
	}
	if !strings.Contains(stderr, "shows code 4821") {
		t.Fatalf("hosts invite told the person %q, want the code to match the ask by", stderr)
	}
	if !strings.Contains(output, "Allowed (ask-0123456789ab): agenthail://pair?secret=abc") || reads.Load() < 3 {
		t.Fatalf("hosts invite printed %q after %d reads, want the link once the person allowed it", output, reads.Load())
	}
}

func TestTheWaitForThePersonOutlastsTheRequestThatRaisedTheAsk(t *testing.T) {
	shortHome(t)
	poll := answerPoll
	answerPoll = 10 * time.Millisecond
	t.Cleanup(func() { answerPoll = poll })
	var reads atomic.Int32
	serveLocalSocket(t, http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.Method == http.MethodPost && r.URL.Path == "/api/v1/pairings":
			w.WriteHeader(http.StatusAccepted)
			_ = json.NewEncoder(w).Encode(map[string]string{"askId": "ask-0123456789ab", "description": "Create a link that pairs another host with this one", "code": "4821", "claim": "secret-claim"})
		case r.Method == http.MethodGet && r.URL.Path == "/api/v1/approvals":
			status := map[bool]string{true: "pending", false: "ran"}[reads.Add(1) < 25]
			_ = json.NewEncoder(w).Encode(map[string]string{"status": status, "result": "agenthail://pair?secret=abc"})
		default:
			w.WriteHeader(http.StatusNotFound)
		}
	}))
	ctx, cancel := context.WithTimeout(context.Background(), 50*time.Millisecond)
	defer cancel()
	var err error
	_, _ = captureStderr(t, func() error {
		_, err = localSocketClient(daemonctl.LocalSocketPath()).personCall(ctx, http.MethodPost, "/api/v1/pairings", nil, map[string]string{"name": "Agenthail host"})
		return nil
	})
	var asked *askedPerson
	if !errors.As(err, &asked) || asked.allowed != "agenthail://pair?secret=abc" {
		t.Fatalf("personCall = %v after %d reads, want the link the person allowed after the request's own deadline passed", err, reads.Load())
	}
}
