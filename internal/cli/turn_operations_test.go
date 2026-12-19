package cli

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"testing"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func TestThreadCreateClaudeForwardsAdvancedOptions(t *testing.T) {
	cwd := t.TempDir()
	starter := &starterCLISurface{cliSurface: &cliSurface{kind: surface.KindClaude}, session: &surface.Session{ID: "claude-new", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Cwd: cwd}}
	app := threadFixture(t, starter)
	serveCreates(t, app)
	output, err := captureStdout(t, func() error {
		return app.Run([]string{"thread", "create", "claude", "hello", "--cwd", cwd, "--effort", "high", "--permission-mode", "plan", "--json"})
	})
	if err != nil || !strings.Contains(output, `"id":"claude-new"`) || len(starter.options) != 1 {
		t.Fatal(output, err, starter.options)
	}
	if got := starter.options[0]; got.Effort != "high" || got.PermissionMode != "plan" || got.Message != "hello" {
		t.Fatalf("options=%+v", got)
	}
}

func TestThreadOperationJSONFailurePreservesUnknown(t *testing.T) {
	adapter := &lifecycleCLISurface{cliSurface: &cliSurface{kind: surface.KindClaude}}
	app, _ := cliFixture(t, adapter.cliSurface)
	app.Surfaces[0].Surface = adapter
	session := surface.Session{ID: "stopped", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI}
	if err := app.Registry.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	if err := app.Registry.SetAlias("worker", session.ID); err != nil {
		t.Fatal(err)
	}
	for _, target := range []string{"@worker", "claude:stopped"} {
		output, err := captureStdout(t, func() error { return app.Run([]string{"thread", "resume", target, "--json"}) })
		if err == nil || !strings.Contains(output, `"unknown":true`) || !strings.Contains(output, `"ok":false`) {
			t.Fatal(output, err)
		}
	}
}

func TestThreadResumeRegistersTheSessionItReached(t *testing.T) {
	adapter := &resumingCLISurface{cliSurface: &cliSurface{kind: surface.KindClaude}}
	app, _ := cliFixture(t, adapter.cliSurface)
	app.Surfaces[0].Surface = adapter
	session := surface.Session{ID: "job", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeBackground, Status: surface.StatusOffline}
	if err := app.Registry.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	if err := app.Registry.SetAlias("worker", session.ID); err != nil {
		t.Fatal(err)
	}
	if output, err := captureStdout(t, func() error { return app.Run([]string{"thread", "resume", "@worker", "--json"}) }); err != nil {
		t.Fatal(output, err)
	}
	stored, err := app.Registry.Session("job")
	if err != nil || stored.RuntimeKind != surface.RuntimeClaudeHost || stored.PID != 4242 {
		t.Fatalf("stored=%+v err=%v, want the host process it reached", stored, err)
	}
}

type resumingCLISurface struct{ *cliSurface }

func (*resumingCLISurface) SessionAction(_ context.Context, session *surface.Session, action string) (map[string]any, error) {
	if action == "resume" {
		session.RuntimeKind, session.PID, session.Transport, session.Status = surface.RuntimeClaudeHost, 4242, "uds", surface.StatusIdle
	}
	return map[string]any{"sessionId": session.ID, "action": action}, nil
}

type lifecycleCLISurface struct{ *cliSurface }

func (*lifecycleCLISurface) SessionAction(context.Context, *surface.Session, string) (map[string]any, error) {
	return nil, surface.DeliveryOutcomeUnknown(fmt.Errorf("native reply lost"))
}

func TestThreadForkPassesLastTurnAndRejectsRemovedFlags(t *testing.T) {
	source := surface.Session{ID: "source", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Cwd: "/source"}
	adapter := &forkCLISurface{cliSurface: &cliSurface{kind: surface.KindCodex, sessions: map[string]surface.Session{"source": source}}}
	app, _ := cliFixture(t, adapter.cliSurface)
	app.Surfaces[0].Surface = adapter
	if err := app.Registry.RecordObservedSession(source); err != nil {
		t.Fatal(err)
	}
	if err := app.Registry.SetAlias("src", "source"); err != nil {
		t.Fatal(err)
	}
	output, err := captureStdout(t, func() error {
		return app.Run([]string{"thread", "fork", "@src", "--last-turn", "turn-2", "--json"})
	})
	if err != nil || !strings.Contains(output, `"id":"forked"`) || len(adapter.options) != 1 || adapter.options[0] != (surface.ForkOptions{LastTurnID: "turn-2"}) {
		t.Fatal(output, err, adapter.options)
	}
	for _, flag := range []string{"--cwd", "--before-turn"} {
		if _, err := captureStdout(t, func() error { return app.Run([]string{"thread", "fork", "@src", flag, "x", "--json"}) }); err == nil {
			t.Fatalf("%s accepted", flag)
		}
	}
	if len(adapter.options) != 1 {
		t.Fatal("a rejected flag reached the surface", adapter.options)
	}
	if origin, found, err := app.Registry.SessionOrigin("forked"); err != nil || !found || origin.Via != registry.OriginPerson {
		t.Fatalf("a fork from a terminal is not recorded as the person's: origin=%+v found=%v err=%v", origin, found, err)
	}
	if err := app.Run([]string{"thread", "fork", "@src", "--from", "@nobody"}); err == nil || len(adapter.options) != 1 {
		t.Fatalf("an unknown --from forked: err=%v", err)
	}
	if _, err := captureStdout(t, func() error { return app.Run([]string{"thread", "fork", "@src", "--from", "@src", "--json"}) }); err != nil {
		t.Fatal(err)
	}
	if origin, _, err := app.Registry.SessionOrigin("forked-2"); err != nil || origin != registry.OriginOf("forked-2", "source") {
		t.Fatalf("a fork --from @src is not recorded as started by it: origin=%+v err=%v", origin, err)
	}
}

type forkCLISurface struct {
	*cliSurface
	options []surface.ForkOptions
}

func (s *forkCLISurface) ForkSession(_ context.Context, session *surface.Session, options surface.ForkOptions) (*surface.Session, error) {
	s.options = append(s.options, options)
	fork := *session
	fork.ID = "forked"
	if len(s.options) > 1 {
		fork.ID = fmt.Sprintf("forked-%d", len(s.options))
	}
	return &fork, nil
}

type queueCLISurface struct {
	*cliSurface
	requests []surface.NativeQueueRequest
	fail     error
}

func (s *queueCLISurface) NativeQueue(_ context.Context, _ *surface.Session, request surface.NativeQueueRequest) (map[string]any, error) {
	s.requests = append(s.requests, request)
	return map[string]any{"ok": true}, s.fail
}

func TestThreadQueueAddWithoutClientIDGetsOne(t *testing.T) {
	source := surface.Session{ID: "source", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Cwd: "/source"}
	adapter := &queueCLISurface{cliSurface: &cliSurface{kind: surface.KindCodex, sessions: map[string]surface.Session{"source": source}}}
	app, _ := cliFixture(t, adapter.cliSurface)
	app.Surfaces[0].Surface = adapter
	if err := app.Registry.RecordObservedSession(source); err != nil {
		t.Fatal(err)
	}
	queue := func(args ...string) error {
		_, err := captureStdout(t, func() error { return app.Run(append([]string{"thread", "queue", "codex:source"}, args...)) })
		return err
	}
	if err := queue("add", "then", "tag", "it"); err != nil {
		t.Fatal(err)
	}
	if err := queue("add", "then", "tag", "it"); err != nil {
		t.Fatal(err)
	}
	if err := queue("add", "keep", "--client-id", "mine"); err != nil {
		t.Fatal(err)
	}
	if err := queue("list"); err != nil {
		t.Fatal(err)
	}
	got := adapter.requests
	if len(got) != 4 || got[0].ClientID == "" || got[0].ClientID == got[1].ClientID || got[2].ClientID != "mine" || got[3].ClientID != "" {
		t.Fatalf("requests=%+v, want a fresh id per add without --client-id, the given one kept, none on list", got)
	}
	adapter.fail = errors.New("app-server closed")
	err := queue("add", "once", "more")
	if generated := adapter.requests[4].ClientID; err == nil || !strings.Contains(err.Error(), "--client-id "+generated) {
		t.Fatalf("err=%v, want it to name the generated id %q to retry with", err, generated)
	}
}

func TestAThreadQueueAddRecordsWhoQueuedIt(t *testing.T) {
	app, fake := scopedFixture(t, &scopeServer{accepted: `{"targetId":"target"}`})
	adapter := &queueCLISurface{cliSurface: fake}
	app.Surfaces[0].Surface = adapter
	add := func(clientID string) string {
		t.Helper()
		if _, err := captureStdout(t, func() error {
			return app.Run([]string{"thread", "queue", "codex:target", "add", "next", "--client-id", clientID})
		}); err != nil {
			t.Fatal(err)
		}
		sender, _, err := app.Registry.MessageSender(clientID)
		if err != nil {
			t.Fatal(err)
		}
		return sender
	}
	if sender := add("from-terminal"); sender != surface.PersonSessionID {
		t.Fatalf("a queue add from the person's terminal was recorded from %q", sender)
	}
	t.Setenv("AGENTHAIL_SESSION_ID", "worker")
	if sender := add("from-worker"); sender != "worker" {
		t.Fatalf("a queue add from the worker was recorded from %q", sender)
	}
}
