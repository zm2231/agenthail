package cli

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"maps"
	"net/http"
	"net/url"
	"strconv"
	"strings"

	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

// cmdRequests lists what a session waits on a person for.
func (a *App) cmdRequests(args []string) error {
	positional := stripFlags(args)
	if len(positional) != 1 {
		return fmt.Errorf("usage: agenthail requests <target> [--json]")
	}
	ctx, cancel, err := a.timedContext(args, controlCommandTimeout)
	if err != nil {
		return err
	}
	defer cancel()
	state, label, err := a.requestState(ctx, positional[0])
	if err != nil {
		return err
	}
	if hasFlag(args, "--json") {
		return emit(state)
	}
	if len(state.Requests) == 0 {
		fmt.Printf("%s has no open requests\n", label)
		return nil
	}
	for _, request := range state.Requests {
		printRequest(request)
	}
	return nil
}

// cmdAnswer answers a session's oldest open request, or the one --request
// names: allow, always, deny, or for a question its answer.
func (a *App) cmdAnswer(args []string) error {
	positional := stripFlags(args)
	usage := fmt.Errorf(`usage: agenthail answer <target> <allow|always|deny|never|stop|"answer"> [--request <id>] [--reason "text"] [--answers '{"question":"answer"}'] [--json]
a question that asks for a secret takes no answer here: it is asked for, or read from stdin`)
	if len(positional) < 1 || len(positional) > 2 {
		return usage
	}
	ctx, cancel, err := a.timedContext(args, controlCommandTimeout)
	if err != nil {
		return err
	}
	defer cancel()
	reply := ""
	if len(positional) == 2 {
		reply = positional[1]
	}
	sess, _, remote, err := a.resolveAnyTarget(ctx, positional[0])
	if err != nil {
		return err
	}
	if err := a.answerScope(ctx, sess, remote, reply); err != nil {
		return err
	}
	unanswered := len(positional) == 1 && flagVal(args, "--answers") == ""
	if requestID := flagVal(args, "--request"); strings.HasPrefix(requestID, turnWaitRequestPrefix) {
		if unanswered {
			return usage
		}
		if reply == "snooze" {
			return a.snoozeWait(ctx, positional[0], requestID, flagVal(args, "--minutes"), flagVal(args, "--until"), hasFlag(args, "--json"))
		}
		return a.passOnWait(ctx, positional[0], requestID, reply, flagVal(args, "--reason"), hasFlag(args, "--json"))
	}
	state, label, err := a.requestState(ctx, positional[0])
	if err != nil {
		return err
	}
	request, err := pickRequest(state.Requests, flagVal(args, "--request"))
	if err != nil {
		return fmt.Errorf("%s: %w", label, err)
	}
	if unanswered && len(secretQuestions(request)) == 0 {
		return usage
	}
	decision, err := requestDecision(request, reply, flagVal(args, "--answers"), flagVal(args, "--reason"))
	if err != nil {
		return err
	}
	if len(secretQuestions(request)) > 0 {
		if err := addSecretAnswers(request, &decision); err != nil {
			return err
		}
		if ctx, cancel, err = a.timedContext(args, controlCommandTimeout); err != nil {
			return err
		}
		defer cancel()
	}
	outcome, err := a.respond(ctx, positional[0], request.ID, decision)
	if errors.Is(err, surface.ErrRequestStale) {
		return fmt.Errorf("%s: %w", label, err)
	}
	if err != nil {
		return err
	}
	if hasFlag(args, "--json") {
		return emit(map[string]string{"requestId": request.ID, "outcome": outcome})
	}
	fmt.Printf("%s %s for %s\n", request.ID, outcome, label)
	return nil
}

// cmdPermissionMode reads or changes the permission mode of a session the
// Claude host runs.
func (a *App) cmdPermissionMode(args []string) error {
	positional := stripFlags(args)
	if len(positional) < 1 || len(positional) > 2 {
		return fmt.Errorf("usage: agenthail permission-mode <target> [acceptEdits|auto|bypassPermissions|manual|dontAsk|plan] [--json] [--timeout 30s]")
	}
	ctx, cancel, err := a.timedContext(args, controlCommandTimeout)
	if err != nil {
		return err
	}
	defer cancel()
	if len(positional) == 1 {
		state, err := a.permissionModeState(ctx, positional[0])
		if err != nil {
			return err
		}
		if hasFlag(args, "--json") {
			return emit(map[string]string{"permissionMode": state.PermissionMode})
		}
		fmt.Println(permissionModeLabel(state.PermissionMode))
		return nil
	}
	mode := positional[1]
	sess, surf, remote, err := a.resolveAnyTarget(ctx, positional[0])
	if err != nil {
		return err
	}
	if err := a.controlScope(ctx, sess, remote); err != nil {
		return err
	}
	if remote != nil {
		data, err := a.remoteAction(ctx, remote, "permission-mode", map[string]any{"action": "permission-mode", "permissionMode": mode})
		if err != nil {
			return err
		}
		var result surface.ControlResult
		if err := json.Unmarshal(data, &result); err != nil {
			return fmt.Errorf("decode permission-mode answer for %s: %w", remote.Label(), err)
		}
		if hasFlag(args, "--json") {
			return emit(result)
		}
		printControl(remote.Label(), &result)
		return nil
	}
	controller, ok := surf.(surface.Controller)
	if !ok || !surface.EffectiveCapabilities(surf, sess).PermissionMode {
		return fmt.Errorf("%s cannot change its permission mode while it runs", a.resolveDisplay(sess.ID))
	}
	if err := a.ensureLiveTarget(ctx, sess, surf); err != nil {
		return err
	}
	result, controlErr := controller.Control(ctx, sess, surface.ControlRequest{Action: "permission-mode", Value: mode})
	if controlErr == nil {
		a.recordHistory(registry.HistoryEntry{Kind: "permission-mode", SessionID: sess.ID, Message: mode, Result: "changed by " + daemonapi.CLIActor})
	}
	return a.printControlResult(sess, result, controlErr, args)
}

// A running daemon holds open requests, terminal Claude prompts included.
func (a *App) requestState(ctx context.Context, target string) (surface.RequestState, string, error) {
	sess, _, remote, err := a.resolveAnyTarget(ctx, target)
	if err != nil {
		return surface.RequestState{}, "", err
	}
	if remote != nil {
		return a.daemonRequests(ctx, remote.ID, remote.Label())
	}
	label := a.resolveDisplay(sess.ID)
	if !a.daemonIsRunning() {
		return surface.RequestState{}, "", errRequestsNeedDaemon
	}
	return a.daemonRequests(ctx, sess.ID, label)
}

func (a *App) requestCaller(ctx context.Context) (string, error) {
	if !a.agentEnvironment() {
		return "", nil
	}
	return a.agentCaller(ctx)
}

var errRequestsNeedDaemon = errors.New("open requests are held by the Agenthail daemon, which is not running; start it with agenthail daemon start")

func (a *App) permissionModeState(ctx context.Context, target string) (surface.RequestState, error) {
	sess, surf, remote, err := a.resolveAnyTarget(ctx, target)
	if err != nil {
		return surface.RequestState{}, err
	}
	if remote != nil || a.daemonIsRunning() {
		state, _, err := a.requestState(ctx, target)
		return state, err
	}
	responder, ok := surf.(surface.Responder)
	if !ok || !surface.EffectiveCapabilities(surf, sess).Respond {
		return surface.RequestState{}, fmt.Errorf("%s does not take answers through Agenthail", a.resolveDisplay(sess.ID))
	}
	return responder.Requests(ctx, sess)
}

func (a *App) daemonRequests(ctx context.Context, sessionID, label string) (surface.RequestState, string, error) {
	client, err := a.daemonAPI()
	if err != nil {
		return surface.RequestState{}, "", err
	}
	caller, err := a.requestCaller(ctx)
	if err != nil {
		return surface.RequestState{}, "", err
	}
	query := url.Values{"sessionId": {sessionID}}
	if caller != "" {
		query.Set("reader", caller)
	}
	var state surface.RequestState
	if err := client.getJSON(ctx, "/api/v1/requests", query, &state); err != nil {
		return surface.RequestState{}, "", fmt.Errorf("read requests of %s: %w", label, err)
	}
	return state, label, nil
}

func (a *App) respond(ctx context.Context, target, requestID string, decision surface.Response) (string, error) {
	return a.respondWith(ctx, target, requestID, decision, nil)
}

func (a *App) respondWith(ctx context.Context, target, requestID string, decision surface.Response, extra map[string]any) (string, error) {
	sess, _, remote, err := a.resolveAnyTarget(ctx, target)
	if err != nil {
		return "", err
	}
	payload := map[string]any{"action": "respond", "requestId": requestID, "decision": decision}
	maps.Copy(payload, extra)
	caller, err := a.requestCaller(ctx)
	if err != nil {
		return "", err
	}
	if caller != "" {
		payload["sourceSessionId"] = caller
	}
	if remote != nil {
		data, err := a.remoteAction(ctx, remote, "answer", payload)
		if err != nil {
			if strings.Contains(err.Error(), surface.ErrRequestStale.Error()) {
				return "", surface.ErrRequestStale
			}
			return "", err
		}
		var result struct {
			Outcome string `json:"outcome"`
		}
		if err := json.Unmarshal(data, &result); err != nil {
			return "", fmt.Errorf("decode answer for %s: %w", remote.Label(), err)
		}
		return result.Outcome, nil
	}
	if !a.daemonIsRunning() {
		return "", errRequestsNeedDaemon
	}
	payload["sessionId"] = sess.ID
	client, err := a.daemonAPI()
	if err != nil {
		return "", err
	}
	data, status, err := client.action(ctx, payload)
	if status == http.StatusConflict {
		return "", surface.ErrRequestStale
	}
	if err != nil {
		return "", err
	}
	var response struct {
		Result struct {
			Outcome string `json:"outcome"`
		} `json:"result"`
	}
	if err := json.Unmarshal(data, &response); err != nil {
		return "", fmt.Errorf("decode the answer for %s: %w", a.resolveDisplay(sess.ID), err)
	}
	return response.Result.Outcome, nil
}

func (a *App) recordHistory(entry registry.HistoryEntry) {
	if a.registry() != nil {
		_ = a.registry().RecordHistory(entry)
	}
}

func pickRequest(requests []surface.Request, id string) (surface.Request, error) {
	if len(requests) == 0 {
		return surface.Request{}, fmt.Errorf("no open requests")
	}
	if id == "" {
		return requests[0], nil
	}
	for _, request := range requests {
		if request.ID == id {
			return request, nil
		}
	}
	return surface.Request{}, fmt.Errorf("%w: no open request %s", surface.ErrRequestStale, id)
}

// requestDecision reads a person's reply to request. An approval takes allow,
// always or deny, and never or stop when it offers them; deny with a reason
// tells the session why. A question takes deny, or its answer: a number picks
// that option, other text is the answer itself, and --answers answers several
// questions at once. An MCP server's request takes deny, or allow with
// --answers holding its form's field values. An ask Agenthail raised takes
// an option by number or label, escalate from the agent it is routed to, or,
// unless it takes only its options, the answer itself.
func requestDecision(request surface.Request, reply, answers, reason string) (surface.Response, error) {
	switch request.Kind {
	case surface.WaitingInput:
		return inputDecision(request, reply, answers)
	case surface.WaitingAsk:
		return askDecision(request, reply, answers, reason)
	}
	choose := func(id string) (surface.Response, error) { return surface.Response{Choices: []string{id}}, nil }
	switch reply {
	case "deny":
		if reason == "" {
			return choose("deny")
		}
		if request.Kind == surface.WaitingQuestion {
			return surface.Response{Choices: []string{"deny"}, Message: reason}, nil
		}
		if request.NoReason {
			return surface.Response{}, fmt.Errorf("request %s takes no reason with a denial", request.ID)
		}
		return surface.Response{Choices: []string{"reply"}, Message: reason}, nil
	case "never", "stop":
		if request.Kind == surface.WaitingQuestion {
			return surface.Response{}, fmt.Errorf("request %s is a question: answer with an option's number, your own text, or deny", request.ID)
		}
		if reply == "never" && !request.AlwaysDeny {
			return surface.Response{}, fmt.Errorf("request %s offers no rule to always deny it", request.ID)
		}
		if reply == "stop" && !request.Stoppable {
			return surface.Response{}, fmt.Errorf("request %s offers no denial that stops the turn", request.ID)
		}
		return choose(reply)
	case "allow", "always":
		if request.Kind == surface.WaitingQuestion {
			return surface.Response{}, fmt.Errorf("request %s is a question: answer with an option's number, your own text, or deny", request.ID)
		}
		return choose(reply)
	}
	if request.Kind != surface.WaitingQuestion {
		return surface.Response{}, fmt.Errorf("request %s asks to run %s: answer allow, always, deny, never or stop", request.ID, request.Tool)
	}
	response := surface.Response{Answers: map[string]string{}}
	if answers != "" {
		if err := json.Unmarshal([]byte(answers), &response.Answers); err != nil {
			return surface.Response{}, fmt.Errorf("--answers must be a JSON object of question to answer: %w", err)
		}
	}
	if reply != "" {
		if len(request.Questions) != 1 {
			return surface.Response{}, fmt.Errorf("request %s asks %d questions: answer them with --answers", request.ID, len(request.Questions))
		}
		question := request.WithOptionIDs().Questions[0]
		if index, err := strconv.Atoi(reply); err == nil && index >= 1 && index <= len(question.Options) {
			return choose(question.Options[index-1].ID)
		}
		response.Answers[question.Question] = reply
	}
	return response, nil
}

func askDecision(request surface.Request, reply, answers, reason string) (surface.Response, error) {
	request = request.WithOptionIDs()
	if request.OptionsOnly && (answers != "" || reason != "") {
		return surface.Response{}, fmt.Errorf("request %s takes only one of its options: %s", request.ID, optionList(request))
	}
	response := surface.Response{Answers: map[string]string{}, Message: reason}
	if answers != "" {
		if err := json.Unmarshal([]byte(answers), &response.Answers); err != nil {
			return surface.Response{}, fmt.Errorf("--answers must be a JSON object of question to answer: %w", err)
		}
	}
	if reply == "" {
		return response, nil
	}
	if len(request.Questions) != 1 {
		return surface.Response{}, fmt.Errorf("request %s asks %d questions: answer them with --answers", request.ID, len(request.Questions))
	}
	question := request.Questions[0]
	for index, option := range question.Options {
		if reply == strconv.Itoa(index+1) || strings.EqualFold(reply, option.Label) || reply == option.ID {
			return surface.Response{Choices: []string{option.ID}, Message: reason}, nil
		}
	}
	if reply == "escalate" {
		return surface.Response{Choices: []string{reply}}, nil
	}
	if request.OptionsOnly {
		return surface.Response{}, fmt.Errorf("request %s takes one of its options: %s", request.ID, optionList(request))
	}
	response.Answers[question.Question] = reply
	return response, nil
}

func optionList(request surface.Request) string {
	var options []string
	for _, question := range request.Questions {
		for index, option := range question.Options {
			options = append(options, fmt.Sprintf("%d. %s", index+1, option.Label))
		}
	}
	return strings.Join(options, ", ")
}

func inputDecision(request surface.Request, reply, answers string) (surface.Response, error) {
	switch {
	case reply == "deny":
		return surface.Response{Choices: []string{"deny"}}, nil
	case reply != "" && reply != "allow":
		return surface.Response{}, fmt.Errorf("request %s asks for input: answer allow, with --answers for its fields, or deny", request.ID)
	case answers == "":
		return surface.Response{Choices: []string{"allow"}}, nil
	}
	var content map[string]json.RawMessage
	if err := json.Unmarshal([]byte(answers), &content); err != nil {
		return surface.Response{}, fmt.Errorf("--answers must be a JSON object of field to value: %w", err)
	}
	return surface.Response{Choices: []string{"allow"}, Content: json.RawMessage(answers)}, nil
}

func printRequest(request surface.Request) {
	summary := request.Title
	if summary == "" {
		summary = request.Tool
	}
	if e := request.Elicitation; e != nil {
		printInputRequest(request.ID, *e)
		return
	}
	fmt.Printf("%s  %s  %s\n", request.ID, request.Kind, summary)
	if request.Description != "" {
		fmt.Printf("  %s\n", request.Description)
	}
	if request.Kind != surface.WaitingQuestion && len(request.Input) > 0 {
		fmt.Printf("  input: %s\n", request.Input)
	}
	for _, question := range request.Questions {
		fmt.Printf("  %s\n", question.Question)
		if question.Secret != nil && *question.Secret {
			fmt.Println("    secret: run agenthail answer without the answer; it is asked for, or read from stdin")
		}
		for i, option := range question.Options {
			fmt.Printf("    %d. %s  %s\n", i+1, option.Label, option.Description)
		}
	}
	if request.Kind == surface.WaitingAsk {
		fmt.Printf("  answer: %s\n", askChoices(request))
		return
	}
	if request.Kind != surface.WaitingQuestion {
		choices := []string{"allow"}
		if request.AlwaysAllow {
			choices = append(choices, "always")
		}
		choices = append(choices, "deny")
		if request.AlwaysDeny {
			choices = append(choices, "never")
		}
		if request.Stoppable {
			choices = append(choices, "stop")
		}
		fmt.Printf("  answer: %s\n", strings.Join(choices, ", "))
	}
}

func askChoices(request surface.Request) string {
	switch {
	case len(request.Questions) != 1:
		return "--answers with each question's answer"
	case len(request.Questions[0].Options) == 0:
		return "your answer"
	case request.OptionsOnly:
		return "an option's number"
	}
	return "an option's number, or your own answer"
}

func printInputRequest(id string, e surface.Elicitation) {
	fmt.Printf("%s  input  %s\n", id, e.Server)
	fmt.Printf("  %s\n", e.Message)
	if e.Mode == "url" {
		fmt.Printf("  open: %s\n", e.URL)
		fmt.Println("  answer: allow once it is open, or deny")
		return
	}
	for _, field := range e.Fields {
		kind := field.Type
		switch {
		case field.MultiSelect:
			kind = "list of " + inputChoices(field.Options)
		case len(field.Options) > 0:
			kind = "one of " + inputChoices(field.Options)
		}
		required := ""
		if field.Required {
			required = ", required"
		}
		fmt.Printf("    %s (%s%s)  %s\n", field.Name, kind, required, strings.TrimSpace(field.Title+" "+field.Description))
	}
	if len(e.Fields) == 0 {
		fmt.Println("  answer: allow or deny")
	} else {
		fmt.Println(`  answer: allow --answers '{"field":value}', or deny`)
	}
}

func inputChoices(options []surface.ElicitationOption) string {
	values := make([]string, 0, len(options))
	for _, option := range options {
		values = append(values, strconv.Quote(option.Value))
	}
	return strings.Join(values, ", ")
}

func permissionModeLabel(mode string) string {
	if mode == "" {
		return "default (from Claude settings)"
	}
	return mode
}

const turnWaitRequestPrefix = "turn:"

// passOnWait hands a worker's end-of-turn wait to the person; a wait has no
// answer of its own, since the worker reads the answer as a message.
func (a *App) passOnWait(ctx context.Context, target, requestID, reply, reason string, asJSON bool) error {
	if reply != "escalate" || strings.TrimSpace(reason) == "" {
		return fmt.Errorf(`a wait is answered with agenthail send %s "<answer>"; hold its reminders with agenthail answer %s snooze --request %s [--minutes N | --until <kind>:<target>]; pass it to the person with agenthail answer %s escalate --request %s --reason "<why the person must decide>"`, target, target, requestID, target, requestID)
	}
	outcome, err := a.respond(ctx, target, requestID, surface.Response{Choices: []string{"escalate"}, Message: reason})
	if err != nil {
		return err
	}
	if asJSON {
		return emit(map[string]string{"requestId": requestID, "outcome": outcome})
	}
	fmt.Printf("%s %s for %s\n", requestID, outcome, target)
	return nil
}

// snoozeWait holds a worker's wait's reminders for --minutes, until an event --until names as kind:target (pr:123,
// release:owner/name, task:7, condition:forge free), or for an hour when neither is given.
func (a *App) snoozeWait(ctx context.Context, target, requestID, minutes, until string, asJSON bool) error {
	snooze := map[string]any{}
	if minutes != "" {
		count, err := strconv.Atoi(minutes)
		if err != nil {
			return fmt.Errorf("--minutes takes a whole number of minutes, not %q", minutes)
		}
		snooze["minutes"] = count
	}
	if until != "" {
		kind, event, found := strings.Cut(until, ":")
		if !found || strings.TrimSpace(kind) == "" {
			return fmt.Errorf(`--until takes kind:target, such as pr:123 or condition:"forge free", not %q`, until)
		}
		snooze["until"] = map[string]any{"kind": strings.TrimSpace(kind), "target": strings.TrimSpace(event)}
	}
	outcome, err := a.respondWith(ctx, target, requestID, surface.Response{Choices: []string{"snooze"}}, map[string]any{"waitSnooze": snooze})
	if err != nil {
		return err
	}
	if asJSON {
		return emit(map[string]string{"requestId": requestID, "outcome": outcome})
	}
	fmt.Printf("%s %s for %s\n", requestID, outcome, target)
	return nil
}
