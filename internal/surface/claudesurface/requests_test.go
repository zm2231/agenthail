package claudesurface

import (
	"context"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/zm2231/agenthail/internal/claudehost/claudehosttest"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/surfacetest"
	"github.com/zm2231/agenthail/internal/testkit"
)

// openRequest starts a turn whose text makes the fake Claude ask the host,
// and waits until the session shows the request as what it waits on.
func openRequest(t *testing.T, c *Claude, fixture *claudehosttest.Fixture, text string) (*surface.Session, surface.Request) {
	t.Helper()
	client := fixture.Start(t)
	id := uuid.NewString()
	fixture.Open(t, client, id)
	sess := listedSession(t, c, id)
	ctx := context.Background()
	if _, err := c.SendHumanTurn(surface.WithMessageUUID(ctx, uuid.NewString()), sess, text, nil); err != nil {
		t.Fatal(err)
	}
	var state surface.RequestState
	testkit.Eventually(t, "the open request", 15*time.Second, func() bool {
		var err error
		state, err = c.Requests(ctx, sess)
		if err != nil {
			t.Fatal(err)
		}
		return len(state.Requests) == 1
	})
	return sess, state.Requests[0]
}

func TestAHostRequestIsWhatTheSessionWaitsOnUntilItIsAnswered(t *testing.T) {
	c, fixture := hostedClaude(t)
	sess, request := openRequest(t, c, fixture, "TOOL")
	if request.Kind != surface.WaitingApproval || request.Tool != "Bash" || request.Title != "Claude wants to run true" || string(request.Input) != `{"command":"true"}` || request.AlwaysAllow {
		t.Fatalf("request = %+v", request)
	}
	ctx := context.Background()
	c.host.forget()
	observation, err := c.Observe(ctx, sess)
	if err != nil {
		t.Fatal(err)
	}
	if observation.Status != surface.StatusBusy || observation.WaitingOn == nil || observation.WaitingOn.ID != request.ID || observation.WaitingOn.Kind != surface.WaitingApproval {
		t.Fatalf("observation = %+v, want busy waiting on request %s", observation, request.ID)
	}
	outcome, err := c.Respond(ctx, sess, request.ID, surface.Decision{Behavior: "allow"})
	if err != nil || outcome != "allowed" {
		t.Fatalf("respond = %q, %v", outcome, err)
	}
	if _, err := c.Respond(ctx, sess, request.ID, surface.Decision{Behavior: "allow"}); !errors.Is(err, surface.ErrRequestStale) {
		t.Fatalf("second respond = %v, want stale", err)
	}
	testkit.Eventually(t, "the allowed turn", 15*time.Second, func() bool { return len(fixture.Turns(t, sess.ID)) == 1 })
	if reply := fixture.Turns(t, sess.ID)[0].Reply; reply != "tool:allow:" {
		t.Fatalf("reply = %q", reply)
	}
	c.host.forget()
	observation, err = c.Observe(ctx, sess)
	if err != nil || observation.WaitingOn != nil {
		t.Fatalf("observation after the answer = %+v, %v", observation, err)
	}
}

func TestAHostQuestionIsAnsweredWithItsOptionsAndAWrongSessionIsStale(t *testing.T) {
	c, fixture := hostedClaude(t)
	sess, request := openRequest(t, c, fixture, "QUESTION")
	if request.Kind != surface.WaitingQuestion || len(request.Questions) != 1 || request.Questions[0].Question != "Which color?" || len(request.Questions[0].Options) != 2 {
		t.Fatalf("request = %+v", request)
	}
	ctx := context.Background()
	other := *sess
	other.ID = uuid.NewString()
	if _, err := c.Respond(ctx, &other, request.ID, surface.Decision{Behavior: "allow", Answers: map[string]string{"Which color?": "Red"}}); !errors.Is(err, surface.ErrRequestStale) {
		t.Fatalf("respond for another session = %v, want stale", err)
	}
	if _, err := c.Respond(ctx, sess, request.ID, surface.Decision{Behavior: "allow"}); err == nil || errors.Is(err, surface.ErrRequestStale) {
		t.Fatalf("respond without answers = %v, want invalid", err)
	}
	outcome, err := c.Respond(ctx, sess, request.ID, surface.Decision{Behavior: "allow", Answers: map[string]string{"Which color?": "Blue"}})
	if err != nil || outcome != "answered" {
		t.Fatalf("respond = %q, %v", outcome, err)
	}
	testkit.Eventually(t, "the answered turn", 15*time.Second, func() bool { return len(fixture.Turns(t, sess.ID)) == 1 })
	if reply := fixture.Turns(t, sess.ID)[0].Reply; reply != `question:allow:{"Which color?":"Blue"}` {
		t.Fatalf("reply = %q", reply)
	}
}

func TestAHostMCPFormIsWhatTheSessionWaitsOnAndIsAnsweredWithItsFields(t *testing.T) {
	c, fixture := hostedClaude(t)
	sess, request := openRequest(t, c, fixture, "ELICIT")
	e := request.Elicitation
	if request.Kind != surface.WaitingInput || e == nil || e.Server != "deploy" || e.Mode != "form" || len(e.Fields) != 5 {
		t.Fatalf("request = %+v", request)
	}
	if env := e.Fields[0]; env.Name != "env" || !env.Required || len(env.Options) != 2 || env.Options[1] != (surface.ElicitationOption{Value: "prod", Label: "Production"}) {
		t.Fatalf("env field = %+v", env)
	}
	if replicas := e.Fields[1]; replicas.Type != "integer" || string(replicas.Default) != "2" {
		t.Fatalf("replicas field = %+v", replicas)
	}
	if regions := e.Fields[3]; !regions.MultiSelect || len(regions.Options) != 2 {
		t.Fatalf("regions field = %+v", regions)
	}
	ctx := context.Background()
	c.host.forget()
	observation, err := c.Observe(ctx, sess)
	if err != nil || observation.WaitingOn == nil || observation.WaitingOn.ID != request.ID || observation.WaitingOn.Kind != surface.WaitingInput {
		t.Fatalf("observation = %+v, %v; want waiting on input %s", observation, err, request.ID)
	}
	if _, err := c.Respond(ctx, sess, request.ID, surface.Decision{Behavior: "allow", Content: json.RawMessage(`{"env":"dev"}`)}); err == nil || errors.Is(err, surface.ErrRequestStale) {
		t.Fatalf("respond with a value the field does not take = %v, want invalid", err)
	}
	outcome, err := c.Respond(ctx, sess, request.ID, surface.Decision{Behavior: "allow", Content: json.RawMessage(`{"env":"prod","regions":["eu"]}`)})
	if err != nil || outcome != "accepted" {
		t.Fatalf("respond = %q, %v", outcome, err)
	}
	testkit.Eventually(t, "the accepted turn", 15*time.Second, func() bool { return len(fixture.Turns(t, sess.ID)) == 1 })
	if reply := fixture.Turns(t, sess.ID)[0].Reply; reply != `elicit:accept:{"env":"prod","regions":["eu"]}` {
		t.Fatalf("reply = %q", reply)
	}
}

// A request id is unique only within its session: the fake Claude numbers its
// requests per process, so a second session's first form has the id of the
// form already answered in the first.
func TestAnAnsweredRequestDoesNotHideAnotherSessionsRequestWithTheSameID(t *testing.T) {
	c, fixture := hostedClaude(t)
	first, answered := openRequest(t, c, fixture, "ELICIT")
	ctx := context.Background()
	if _, err := c.Respond(ctx, first, answered.ID, surface.Decision{Behavior: "allow", Content: json.RawMessage(`{"env":"prod"}`)}); err != nil {
		t.Fatal(err)
	}
	second, request := openRequest(t, c, fixture, "ELICIT")
	if request.ID != answered.ID {
		t.Fatalf("the second session's request is %s, the first's %s; the test needs one id in both", request.ID, answered.ID)
	}
	c.host.forget()
	observation, err := c.Observe(ctx, second)
	if err != nil || observation.WaitingOn == nil || observation.WaitingOn.ID != request.ID {
		t.Fatalf("observation = %+v, %v; want waiting on input %s", observation, err, request.ID)
	}
}

func TestAHostSessionChangesModelAndPermissionModeLive(t *testing.T) {
	c, fixture := hostedClaude(t)
	client := fixture.Start(t)
	id := uuid.NewString()
	fixture.Open(t, client, id)
	sess := listedSession(t, c, id)
	ctx := context.Background()
	if _, err := c.Control(ctx, sess, surface.ControlRequest{Action: "permission-mode", Value: "yolo"}); err == nil {
		t.Fatal("an unknown permission mode was accepted")
	}
	result, err := c.Control(ctx, sess, surface.ControlRequest{Action: "permission-mode", Value: "bypassPermissions"})
	if err != nil || result.Output != "bypassPermissions" || result.Evidence != surface.EvidenceDelivered {
		t.Fatalf("permission-mode = %+v, %v", result, err)
	}
	result, err = c.Control(ctx, sess, surface.ControlRequest{Action: "model", Value: "opus"})
	if err != nil || result.Output != "opus" || sess.ConfiguredModel != "opus" {
		t.Fatalf("model = %+v, %v; configured %q", result, err, sess.ConfiguredModel)
	}
	state, err := c.Requests(ctx, sess)
	if err != nil || state.PermissionMode != "bypassPermissions" {
		t.Fatalf("state = %+v, %v", state, err)
	}
	data, err := os.ReadFile(filepath.Join(fixture.ClaudeDir, "controls.jsonl"))
	if err != nil {
		t.Fatal(err)
	}
	var got []string
	for _, line := range claudehosttest.Lines(data) {
		var control struct{ Subtype, Mode, Model string }
		if err := json.Unmarshal(line, &control); err != nil {
			t.Fatal(err)
		}
		got = append(got, control.Subtype+"="+control.Mode+control.Model)
	}
	if strings.Join(got, ",") != "set_permission_mode=bypassPermissions,set_model=opus" {
		t.Fatalf("controls Claude received = %v", got)
	}
}

func TestAPermissionModeChangeNeedsTheHost(t *testing.T) {
	c := surfacetest.InDaemon(NewClaude(nil, t.TempDir()))
	sess := &surface.Session{ID: uuid.NewString(), Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, PID: os.Getpid(), LastActive: time.Now()}
	if _, err := c.Control(context.Background(), sess, surface.ControlRequest{Action: "permission-mode", Value: "plan"}); err == nil {
		t.Fatal("a CLI session changed its permission mode")
	}
	if c.SessionCapabilities(sess).Respond {
		t.Fatal("a CLI session with no prompt held through the hook offered answers")
	}
	if state, err := c.Requests(context.Background(), sess); err != nil || len(state.Requests) != 0 {
		t.Fatalf("requests of a CLI session with no held prompt = %+v, %v", state, err)
	}
}
