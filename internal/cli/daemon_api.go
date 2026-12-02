package cli

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/url"
	"os"
	"os/signal"
	"strings"
	"syscall"
	"time"

	"github.com/google/uuid"
	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/daemonctl"
	"github.com/zm2231/agenthail/internal/dashconfig"
	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
)

type daemonAPIClient struct {
	baseURL    string
	token      string
	httpClient *http.Client
	forward    *forwardedAction
}

// forwardedAction is the target an agent's scope check named, the limits
// the host that owns it checks, and the decision that host applied, which
// says whether the notice the command sends afterwards tells the person.
type forwardedAction struct {
	limits          *daemonapi.ScopeReply
	source          string
	controlDecision string
	ran             string
}

func daemonEndpoint() (string, string, error) {
	config, err := dashconfig.Load()
	if err != nil {
		return "", "", err
	}
	if !config.Enabled {
		return "", "", errors.New("the dashboard is disabled; turn it on with: agenthail dashboard enable")
	}
	tokenBytes, err := os.ReadFile(dashconfig.TokenPath())
	if err != nil {
		return "", "", fmt.Errorf("read dashboard token: %w", err)
	}
	token := strings.TrimSpace(string(tokenBytes))
	if token == "" {
		return "", "", errors.New("dashboard token is empty")
	}
	return "http://" + config.Listen, token, nil
}

func newDaemonAPIClient() (*daemonAPIClient, error) {
	baseURL, token, err := daemonEndpoint()
	if err != nil {
		return nil, err
	}
	return &daemonAPIClient{baseURL: baseURL, token: token, httpClient: &http.Client{}}, nil
}

func (a *App) daemonAPI() (*daemonAPIClient, error) {
	if !a.daemonIsRunning() {
		return nil, errors.New("the daemon is not running; start it with: agenthail daemon start")
	}
	open := newDaemonAPIClient
	if a.daemonAPIOverride != nil {
		open = a.daemonAPIOverride
	}
	client, err := open()
	if client != nil {
		client.forward = &a.forwarded
	}
	return client, err
}

// localDaemonAPI reaches the daemon on its local socket, where it names the
// calling process and refuses the person's writes from inside a session.
func (a *App) localDaemonAPI() (*daemonAPIClient, error) {
	if !a.daemonIsRunning() {
		return nil, errors.New("the daemon is not running; start it with: agenthail daemon start")
	}
	if a.localAPIOverride != nil {
		return a.localAPIOverride()
	}
	if a.daemonAPIOverride != nil {
		return a.daemonAPIOverride()
	}
	path := daemonctl.LocalSocketPath()
	if _, err := os.Stat(path); errors.Is(err, os.ErrNotExist) {
		return nil, fmt.Errorf("the daemon serves no local socket at %s; a daemon from an older build has none, so update Agenthail and restart the daemon", path)
	}
	return localSocketClient(path), nil
}

func localSocketClient(path string) *daemonAPIClient {
	transport := &http.Transport{DialContext: func(ctx context.Context, _, _ string) (net.Conn, error) {
		return (&net.Dialer{}).DialContext(ctx, "unix", path)
	}}
	return &daemonAPIClient{baseURL: "http://agenthail", httpClient: &http.Client{Transport: transport}}
}

// personCall makes a change that is the person's on the local socket. Only
// the signed Agenthail app makes it directly; for anyone else the daemon asks
// the person. A command inside an agent session hears the answer as its next
// message; any other command waits here for it.
func (c *daemonAPIClient) personCall(ctx context.Context, method, path string, query url.Values, payload any) ([]byte, error) {
	response, err := c.do(ctx, method, path, query, payload, nil)
	if err != nil {
		return nil, err
	}
	data, err := hosts.ReadResponse(response)
	if err != nil || response.StatusCode != http.StatusAccepted {
		return data, err
	}
	var asked struct {
		AskID       string `json:"askId"`
		Description string `json:"description"`
		Code        string `json:"code"`
		Claim       string `json:"claim"`
	}
	if json.Unmarshal(data, &asked) != nil || asked.AskID == "" {
		return nil, fmt.Errorf("the daemon accepted %s %s without an ask", method, path)
	}
	if asked.Claim == "" {
		return nil, &askedPerson{askID: asked.AskID}
	}
	return nil, c.awaitAnswer(ctx, asked.AskID, asked.Description, asked.Code, asked.Claim)
}

var (
	answerPoll    = time.Second
	answerLimit   = 10 * time.Minute
	answerRequest = 15 * time.Second
)

// awaitAnswer waits for the person on its own clock: the caller's context
// bounds only the request that raised the ask, and the claim that reads the
// answer lives only in this process.
func (c *daemonAPIClient) awaitAnswer(ctx context.Context, askID, description, code, claim string) error {
	fmt.Fprintf(os.Stderr, "Agenthail asked you to allow this: %s.\nAllow it in the Agenthail app, on your phone, or in the dashboard; the ask shows code %s. Waiting up to %s...\n", description, code, answerLimit)
	started := time.Now()
	wait, cancel := context.WithTimeout(context.WithoutCancel(ctx), answerLimit)
	defer cancel()
	wait, stop := signal.NotifyContext(wait, os.Interrupt, syscall.SIGTERM)
	defer stop()
	for {
		var answer struct {
			Status string `json:"status"`
			Result string `json:"result"`
		}
		poll, done := context.WithTimeout(wait, answerRequest)
		err := c.getJSON(poll, "/api/v1/approvals", url.Values{"id": {askID}, "claim": {claim}}, &answer)
		done()
		if err != nil && wait.Err() == nil && poll.Err() == nil {
			return err
		}
		switch answer.Status {
		case "", "pending":
		case registry.ApprovalRan:
			return &askedPerson{askID: askID, allowed: answer.Result}
		case registry.ApprovalDenied:
			return fmt.Errorf("you denied this (%s)", askID)
		case registry.ApprovalFailed:
			return fmt.Errorf("you allowed this (%s), but it failed: %s", askID, answer.Result)
		default:
			return fmt.Errorf("this was not done (%s): the ask %s", askID, answer.Status)
		}
		select {
		case <-wait.Done():
			waited := time.Since(started).Round(time.Second)
			if errors.Is(context.Cause(wait), context.DeadlineExceeded) {
				return fmt.Errorf("nobody answered within %s; the ask (%s) stays open, but this command no longer waits for it", waited, askID)
			}
			return fmt.Errorf("stopped waiting after %s; the ask (%s) stays open, but this command no longer waits for it", waited, askID)
		case <-time.After(answerPoll):
		}
	}
}

func (c *daemonAPIClient) call(ctx context.Context, method, path string, query url.Values, payload any, header http.Header) ([]byte, int, error) {
	response, err := c.do(ctx, method, path, query, payload, header)
	if err != nil {
		return nil, 0, err
	}
	data, err := hosts.ReadResponse(response)
	return data, response.StatusCode, err
}

func (c *daemonAPIClient) do(ctx context.Context, method, path string, query url.Values, payload any, header http.Header) (*http.Response, error) {
	var body io.Reader
	if payload != nil {
		encoded, err := json.Marshal(payload)
		if err != nil {
			return nil, err
		}
		body = bytes.NewReader(encoded)
	}
	target := strings.TrimRight(c.baseURL, "/") + path
	if len(query) > 0 {
		target += "?" + query.Encode()
	}
	request, err := http.NewRequestWithContext(ctx, method, target, body)
	if err != nil {
		return nil, err
	}
	for key, values := range header {
		for _, value := range values {
			request.Header.Add(key, value)
		}
	}
	if payload != nil {
		request.Header.Set("Content-Type", "application/json")
	}
	if c.token != "" {
		request.Header.Set("Authorization", "Bearer "+c.token)
	}
	response, err := c.httpClient.Do(request)
	if err != nil {
		return nil, fmt.Errorf("reach the local daemon: %w", err)
	}
	return response, nil
}

func (c *daemonAPIClient) getJSON(ctx context.Context, path string, query url.Values, value any) error {
	data, _, err := c.call(ctx, http.MethodGet, path, query, nil, nil)
	if err != nil {
		return err
	}
	return json.Unmarshal(data, value)
}

// action posts one dashboard action with a fresh idempotency key, so the
// daemon can hold and replay it toward a paired host without applying it
// twice.
func (c *daemonAPIClient) action(ctx context.Context, payload map[string]any) ([]byte, int, error) {
	scoped := c.scope(payload)
	header := http.Header{"Idempotency-Key": []string{"cli-" + uuid.NewString()}, daemonapi.ActionActorHeader: []string{daemonapi.CLIActor}}
	data, status, err := c.call(ctx, http.MethodPost, "/api/v1/actions", nil, payload, header)
	if scoped && err == nil {
		c.recordOutcome(data)
	}
	return data, status, err
}

// actionReceipt is action keeping the body of a refusal, whose fields can
// carry a partial outcome.
func (c *daemonAPIClient) actionReceipt(ctx context.Context, payload map[string]any) ([]byte, int, error) {
	scoped := c.scope(payload)
	header := http.Header{"Idempotency-Key": []string{"cli-" + uuid.NewString()}, daemonapi.ActionActorHeader: []string{daemonapi.CLIActor}}
	response, err := c.do(ctx, http.MethodPost, "/api/v1/actions", nil, payload, header)
	if err != nil {
		return nil, 0, err
	}
	defer response.Body.Close()
	data, err := io.ReadAll(io.LimitReader(response.Body, 32<<20))
	if scoped && err == nil && response.StatusCode < 300 {
		c.recordOutcome(data)
	}
	return data, response.StatusCode, err
}

// scope carries the limits the daemon named for this command's target on
// the action for that target, so the host that owns it checks them.
func (c *daemonAPIClient) scope(payload map[string]any) bool {
	if c.forward == nil {
		return false
	}
	limits := c.forward.limits
	if target, _ := payload["sessionId"].(string); limits == nil || target != limits.TargetID || payload["scopeProjectId"] != nil || payload["scopeRank"] != nil {
		return false
	}
	c.forward.ran, _ = payload["action"].(string)
	if limits.ScopeProjectID == "" && limits.ScopeRank == "" {
		return false
	}
	if limits.ScopeProjectID != "" {
		payload["scopeProjectId"] = limits.ScopeProjectID
	}
	if limits.ScopeRank != "" {
		payload["scopeRank"] = limits.ScopeRank
	}
	if limits.ScopeControl != "" {
		payload["scopeOverseen"], payload["scopeControl"] = limits.ScopeOverseen, limits.ScopeControl
	}
	if source, _ := payload["sourceSessionId"].(string); source == "" && c.forward.source != "" {
		payload["sourceSessionId"] = c.forward.source
	}
	return true
}

func (c *daemonAPIClient) recordOutcome(data []byte) {
	var reply struct {
		ControlDecision string `json:"controlDecision"`
	}
	if json.Unmarshal(data, &reply) == nil {
		c.forward.controlDecision = reply.ControlDecision
	}
}
