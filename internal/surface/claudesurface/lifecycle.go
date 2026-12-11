package claudesurface

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"time"

	"github.com/google/uuid"
	"github.com/zm2231/agenthail/internal/claudehost"
	"github.com/zm2231/agenthail/internal/surface"
)

type claudeBackground struct {
	ID        string `json:"id"`
	SessionID string `json:"sessionId"`
	Cwd       string `json:"cwd"`
	Name      string `json:"name"`
	Kind      string `json:"kind"`
	State     string `json:"state"`
	PID       int    `json:"pid"`
}

// backgroundCommand runs claude against one config root; "" is the primary.
// Only a root other than the primary is named in the command's environment.
// A command that names no folder runs in the home folder.
func (c *Claude) backgroundCommand(ctx context.Context, root, cwd string, args ...string) ([]byte, error) {
	binary, err := surface.ClaudeBinary(c.home)
	if err != nil {
		return nil, surface.DeliveryUnavailable(err)
	}
	if cwd == "" {
		cwd = c.home
	}
	cmd := surface.ProcessGroupCommand(ctx, binary, args...)
	cmd.WaitDelay = time.Second
	cmd.Dir = cwd
	cmd.Env = claudeCommandEnv(c.home)
	if dir := surface.ClaudeLaunchConfigDir(c.home, root); dir != "" {
		cmd.Env = append(cmd.Env, "CLAUDE_CONFIG_DIR="+dir)
	}
	output, err := cmd.CombinedOutput()
	return output, surface.StartFailure(cmd, err)
}

// claudeCommandEnv is the environment of every Claude Agenthail launches.
// cmux's claude wrapper keys on CMUX_SURFACE_ID to inject a temporary
// --settings file that background jobs persist and replay on resume, after
// the file is gone. Without CMUX_ variables the wrapper passes through. A
// blank CLAUDE_CONFIG_DIR means the default root to Agenthail but is still
// set to Claude Code, which then reads a different keychain credential, so it
// is dropped; a configured one is inherited as it is.
func claudeCommandEnv(home string) []string {
	var env []string
	for _, entry := range surface.AgentEnv(os.Environ()) {
		name, value, _ := strings.Cut(entry, "=")
		if strings.HasPrefix(name, "CMUX_") || name == "CLAUDE_CONFIG_DIR" && strings.TrimSpace(value) == "" {
			continue
		}
		env = append(env, entry)
	}
	return append(env, "HOME="+home)
}

type rootedBackground struct {
	claudeBackground
	root string
}

// backgroundJobs lists root's job catalog, or every root's when root is
// unknown, since a job still starting has written nothing that names its root.
func (c *Claude) backgroundJobs(ctx context.Context, root string) ([]rootedBackground, error) {
	roots := []string{root}
	if root == "" {
		var err error
		if roots, err = surface.ClaudeConfigRoots(c.home); err != nil {
			return nil, err
		}
	}
	var jobs []rootedBackground
	for i, each := range roots {
		// Claude creates the config directory it is pointed at, so listing a
		// configured root that is gone would recreate it signed out.
		if _, err := os.Stat(each); i > 0 && os.IsNotExist(err) {
			continue
		}
		listed, err := c.scanBackgroundSessions(ctx, each)
		if err != nil {
			return nil, err
		}
		for _, job := range listed {
			jobs = append(jobs, rootedBackground{claudeBackground: job, root: each})
		}
	}
	return jobs, nil
}

type claudeBackgroundKey struct {
	c    *Claude
	root string
}

type claudeBackgroundRead struct {
	jobs []claudeBackground
	err  error
}

// scanBackgroundSessions lists root's background jobs once for every session
// a scan in ctx observes; each listing starts a Claude process.
func (c *Claude) scanBackgroundSessions(ctx context.Context, root string) ([]claudeBackground, error) {
	read := surface.ScanShared(ctx, claudeBackgroundKey{c, root}, claudeScanAge, func() claudeBackgroundRead {
		jobs, err := c.backgroundSessions(ctx, root)
		return claudeBackgroundRead{jobs, err}
	})
	return read.jobs, read.err
}

func (c *Claude) backgroundSessions(ctx context.Context, root string) ([]claudeBackground, error) {
	data, err := c.backgroundCommand(ctx, root, "", "agents", "--json", "--all")
	if err != nil {
		return nil, fmt.Errorf("Claude agents: %w: %s", err, string(data))
	}
	var records []claudeBackground
	if err := json.Unmarshal(data, &records); err != nil {
		return nil, fmt.Errorf("parse Claude agents: %w", err)
	}
	return records, nil
}
func validateClaudeStart(options surface.SessionStartOptions) error {
	if strings.TrimSpace(options.Message) == "" {
		return fmt.Errorf("message is required")
	}
	if options.ApprovalPolicy != "" {
		return fmt.Errorf("Claude uses permissionMode, not Codex approvalPolicy")
	}
	if options.Mode != "" || options.ServiceTier != "" || len(options.OutputSchema) > 0 {
		return fmt.Errorf("Claude creation does not support Codex turn options")
	}
	if options.Effort != "" && !slices.Contains([]string{"low", "medium", "high", "xhigh", "max"}, options.Effort) {
		return fmt.Errorf("invalid Claude effort")
	}
	if options.PermissionMode != "" && !validClaudePermissionMode(options.PermissionMode) {
		return fmt.Errorf("invalid Claude permission mode")
	}
	if options.Cwd == "" || !filepath.IsAbs(options.Cwd) {
		return fmt.Errorf("absolute cwd is required")
	}
	return nil
}

// startRoot is the config root a new conversation runs under. An empty choice
// is this process's primary root, the one its placement offered as primary.
func (c *Claude) startRoot(options surface.SessionStartOptions) (string, error) {
	if options.ConfigRoot == "" {
		return filepath.Clean(surface.ClaudeConfigDir(c.home)), nil
	}
	root, err := surface.ResolveClaudeStartRoot(c.home, options.ConfigRoot)
	if err != nil {
		return "", surface.DeliveryTerminal(err, surface.DeliveryInvalidRequest)
	}
	return root, nil
}

var (
	// claudeStartTimeout outlasts the host's own open deadline, so the host,
	// not the caller's deadline, decides whether a slow Claude started.
	claudeStartTimeout = surface.SessionStartTimeout
	// claudeAbandonTimeout bounds closing a conversation whose open was not
	// confirmed, which outlasts the host's close grace.
	claudeAbandonTimeout = 15 * time.Second
)

// StartSession opens a new conversation in the Claude host and sends the
// message as its first turn. The host answers the session's permission
// prompts, and the session has no Remote Control. It returns a session only
// once the host opened it and it was recorded: an open the host did not
// confirm is closed there, so no conversation outlives a start that failed.
func (c *Claude) StartSession(ctx context.Context, options surface.SessionStartOptions) (*surface.Session, *surface.SendResult, error) {
	if err := validateClaudeStart(options); err != nil {
		return nil, nil, err
	}
	root, err := c.startRoot(options)
	if err != nil {
		return nil, nil, err
	}
	ctx, cancel := startContext(ctx)
	defer cancel()
	id := uuid.NewString()
	opened, err := c.hostOpen(ctx, claudehost.OpenRequest{
		SessionID: id, Cwd: options.Cwd, Model: options.Model, PermissionMode: options.PermissionMode,
		Effort: options.Effort, Agent: options.Agent, Name: options.Name,
		ConfigDir: root, ModelPrefix: c.StartModelPrefix(options),
	})
	if err != nil {
		failure := claudeHostDeliveryError(fmt.Errorf("Claude creation: %w", err))
		if surface.IsDeliveryOutcomeUnknown(failure) {
			return nil, nil, c.abandonOpen(id, failure)
		}
		return nil, nil, failure
	}
	session := &surface.Session{ID: id, Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeHost, Transport: "uds", PID: opened.PID, Name: options.Name, Cwd: options.Cwd, Status: surface.StatusIdle, Source: "agenthail", ConfiguredModel: options.Model, LastActive: time.Now()}
	if opened.PID > 0 {
		session.PIDIdentity, _ = processIdentity(opened.PID)
	}
	if err := surface.SessionReady(ctx, *session); err != nil {
		return nil, nil, c.abandonOpen(id, fmt.Errorf("record the new conversation before its first turn: %w", err))
	}
	sent, err := c.sendHostTurn(ctx, session, options.Message, "", nil, surface.SourceSessionID(ctx) == surface.PersonSessionID, false)
	return session, sent, err
}

// startContext keeps the caller's values and its cancellation, as at
// shutdown, but not its deadline, which is shorter than the host's own.
func startContext(caller context.Context) (context.Context, context.CancelFunc) {
	ctx, cancel := context.WithTimeout(context.WithoutCancel(caller), claudeStartTimeout)
	stop := context.AfterFunc(caller, func() {
		if errors.Is(caller.Err(), context.Canceled) {
			cancel()
		}
	})
	return ctx, func() {
		stop()
		cancel()
	}
}

// abandonOpen closes a conversation the start is giving up on. Once the host
// confirms it is closed or was never open, the start failed outright; a host
// that does not answer leaves its outcome unknown.
func (c *Claude) abandonOpen(id string, cause error) error {
	ctx, cancel := context.WithTimeout(context.Background(), claudeAbandonTimeout)
	defer cancel()
	err := c.host.client.Close(ctx, id)
	if err == nil || claudehost.IsCode(err, "not_open") {
		var unknown surface.DeliveryOutcomeUnknownError
		if errors.As(cause, &unknown) {
			return surface.DeliveryUnavailable(fmt.Errorf("%w; the Claude host has closed it", unknown.Err))
		}
		return cause
	}
	return surface.DeliveryOutcomeUnknown(fmt.Errorf("%w; closing it on the Claude host failed too: %w", cause, err))
}

// claudeBackgroundStarter starts a conversation as a Claude Code background
// job, which registers Remote Control. It serves the claude-bg launcher only.
type claudeBackgroundStarter struct{ c *Claude }

func (c *Claude) BackgroundStarter() surface.SessionStarter { return claudeBackgroundStarter{c} }

func (s claudeBackgroundStarter) StartSession(ctx context.Context, options surface.SessionStartOptions) (*surface.Session, *surface.SendResult, error) {
	c := s.c
	if err := validateClaudeStart(options); err != nil {
		return nil, nil, err
	}
	root, err := c.startRoot(options)
	if err != nil {
		return nil, nil, err
	}
	args := []string{"--bg"}
	for _, pair := range [][2]string{{"--model", options.Model}, {"--name", options.Name}, {"--agent", options.Agent}, {"--permission-mode", options.PermissionMode}, {"--effort", options.Effort}} {
		if pair[1] != "" {
			args = append(args, pair[0], pair[1])
		}
	}
	args = append(args, "--", options.Message)
	data, err := c.backgroundCommand(ctx, root, options.Cwd, args...)
	if err != nil {
		return nil, nil, claudeBackgroundRunError("Claude creation", err, data)
	}
	shortID, parseErr := claudeBackgroundID(string(data))
	if parseErr != nil {
		return nil, nil, surface.DeliveryOutcomeUnknown(parseErr)
	}
	deadline := time.NewTimer(10 * time.Second)
	defer deadline.Stop()
	ticker := time.NewTicker(100 * time.Millisecond)
	defer ticker.Stop()
	for {
		records, listErr := c.backgroundSessions(ctx, root)
		if listErr == nil {
			for _, record := range records {
				if record.ID == shortID && record.Kind == "background" && record.SessionID != "" {
					session := &surface.Session{ID: record.SessionID, Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeBackground, Name: record.Name, Cwd: record.Cwd, Status: surface.StatusUnknown, HasLocal: true, Source: "agenthail", ConfiguredModel: options.Model, LastActive: time.Now()}
					return session, nil, nil
				}
			}
		}
		select {
		case <-ctx.Done():
			return nil, nil, surface.DeliveryOutcomeUnknown(ctx.Err())
		case <-deadline.C:
			return nil, nil, surface.DeliveryOutcomeUnknown(fmt.Errorf("Claude started but registration is not yet confirmed: %s", string(data)))
		case <-ticker.C:
		}
	}
}
func (c *Claude) SessionAction(ctx context.Context, session *surface.Session, action string) (map[string]any, error) {
	if !slices.Contains(surface.LifecycleOperations, action) {
		return nil, fmt.Errorf("Claude lifecycle action must be status, stop, resume, or logs")
	}
	root, err := c.conversationRoot(ctx, session.ID)
	if err != nil {
		return nil, err
	}
	if action == "stop" || action == "resume" {
		if err := c.ensureOneHolder(session); err != nil {
			return nil, err
		}
	}
	if action == "resume" && root == "" {
		if err := c.recordedRootGone(session); err != nil {
			return nil, err
		}
	}
	if claudeHosted(session) {
		return c.hostSessionAction(ctx, session, action)
	}
	records, err := c.backgroundJobs(ctx, root)
	if err != nil {
		return nil, err
	}
	for _, record := range records {
		if record.Kind != "background" || record.SessionID != session.ID || session.HolderPID > 0 && record.PID != session.HolderPID {
			continue
		}
		root := record.root
		if action == "status" {
			return map[string]any{"id": record.ID, "sessionId": record.SessionID, "state": record.State}, nil
		}
		if action == "resume" {
			if record.Cwd != "" {
				session.Cwd = record.Cwd
			}
			resumed, err := c.reach(ctx, session)
			if err != nil {
				return nil, err
			}
			return map[string]any{"id": record.ID, "sessionId": record.SessionID, "action": action, "unchanged": !resumed.started, "state": string(session.Status)}, nil
		}
		output, err := c.backgroundCommand(ctx, root, "", action, record.ID)
		if err != nil {
			var path *fs.PathError
			if surface.IsDeliveryUnavailable(err) || errors.As(err, &path) {
				return nil, surface.DeliveryUnavailable(fmt.Errorf("Claude %s: %w", action, err))
			}
			if action != "logs" {
				return nil, surface.DeliveryOutcomeUnknown(fmt.Errorf("Claude %s: %w: %s", action, err, string(output)))
			}
			return nil, err
		}
		return map[string]any{"id": record.ID, "sessionId": record.SessionID, "action": action, "output": string(output)}, nil
	}
	return nil, errNotBackground
}

var errNotBackground = errors.New("session is not a Claude background agent")

// StopRun leaves a conversation that runs in a terminal running: that process
// is the person's, not Agenthail's.
func (c *Claude) StopRun(ctx context.Context, session *surface.Session) (surface.RunStop, error) {
	switch session.RuntimeKind {
	case surface.RuntimeClaudeHost:
		err := c.host.client.Close(ctx, session.ID)
		if claudehost.IsCode(err, "not_open") {
			return surface.RunStop{}, nil
		}
		if err != nil {
			return surface.RunStop{}, claudeHostDeliveryError(err)
		}
		return surface.RunStop{Stopped: true}, nil
	case surface.RuntimeClaudeBackground:
		_, err := c.SessionAction(ctx, session, "stop")
		if errors.Is(err, errNotBackground) {
			return surface.RunStop{}, nil
		}
		if err != nil {
			return surface.RunStop{}, err
		}
		return surface.RunStop{Stopped: true}, nil
	}
	if session.Ended || session.PID <= 0 {
		return surface.RunStop{}, nil
	}
	return surface.RunStop{NotStopped: "it runs in a terminal outside Agenthail"}, nil
}

// hostSessionAction runs a lifecycle action on a session the Claude host
// runs. Stop closes it in the host; the conversation resumes on the next
// message or resume. Logs is what its Claude process wrote to stderr, which
// the host keeps while the session is open; the conversation itself is the
// transcript.
func (c *Claude) hostSessionAction(ctx context.Context, session *surface.Session, action string) (map[string]any, error) {
	switch action {
	case "status":
		listing, err := c.host.client.List(ctx)
		if err != nil {
			return nil, surface.DeliveryUnavailable(err)
		}
		for _, hosted := range listing.Sessions {
			if hosted.SessionID == session.ID {
				return map[string]any{"sessionId": session.ID, "state": hosted.State, "pid": hosted.PID}, nil
			}
		}
		return map[string]any{"sessionId": session.ID, "state": "closed"}, nil
	case "stop":
		err := c.host.client.Close(ctx, session.ID)
		if claudehost.IsCode(err, "not_open") {
			return map[string]any{"sessionId": session.ID, "action": action, "unchanged": true}, nil
		}
		if err != nil {
			return nil, claudeHostDeliveryError(err)
		}
		return map[string]any{"sessionId": session.ID, "action": action}, nil
	case "resume":
		resumed, err := c.reach(ctx, session)
		if err != nil {
			return nil, err
		}
		return map[string]any{"sessionId": session.ID, "action": action, "unchanged": !resumed.started, "state": string(session.Status)}, nil
	case "logs":
		logs, err := c.host.client.Logs(ctx, session.ID)
		if claudehost.IsCode(err, "not_open") {
			return nil, fmt.Errorf("Claude session %s is not open in the host, which keeps its process log only while it runs; read the conversation with agenthail last", session.ID)
		}
		if claudehost.IsCode(err, "invalid") {
			return nil, fmt.Errorf("the running Claude host predates session logs; it reports them once the next Agenthail install replaces it: %w", err)
		}
		if err != nil {
			return nil, claudeHostDeliveryError(err)
		}
		return map[string]any{"sessionId": session.ID, "action": action, "pid": logs.PID, "output": logs.Stderr}, nil
	default:
		return nil, fmt.Errorf("Claude lifecycle action must be status, stop, resume, or logs")
	}
}

var claudeANSI = regexp.MustCompile(`\x1b\[[0-9;]*m`)
var claudeBackgroundLine = regexp.MustCompile(`(?m)^backgrounded · ([A-Za-z0-9_-]+)(?: |$)`)

// claudeBackgroundRunError classifies a failed `claude --bg` run. Claude prints
// the background ID once a job exists, so a run that never started, or exited
// on its own without printing one, started nothing.
func claudeBackgroundRunError(action string, err error, output []byte) error {
	var unavailable surface.DeliveryUnavailableError
	if errors.As(err, &unavailable) {
		return surface.DeliveryUnavailable(fmt.Errorf("%s: %w: %s", action, unavailable.Err, strings.TrimSpace(string(output))))
	}
	failure := fmt.Errorf("%s: %w: %s", action, err, strings.TrimSpace(string(output)))
	var exit *exec.ExitError
	var path *fs.PathError
	switch {
	case errors.As(err, &exit):
		if exit.Exited() && !claudeBackgroundLine.MatchString(claudeANSI.ReplaceAllString(string(output), "")) {
			return surface.DeliveryUnavailable(failure)
		}
	case errors.As(err, &path):
		return surface.DeliveryUnavailable(failure)
	}
	return surface.DeliveryOutcomeUnknown(failure)
}

func claudeBackgroundID(output string) (string, error) {
	matches := claudeBackgroundLine.FindStringSubmatch(claudeANSI.ReplaceAllString(output, ""))
	if len(matches) != 2 {
		return "", fmt.Errorf("Claude returned no background session ID; inspect claude agents before retrying")
	}
	return matches[1], nil
}
