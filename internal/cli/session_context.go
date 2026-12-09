package cli

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"os"
	"time"

	"github.com/zm2231/agenthail/internal/agentcard"
	"github.com/zm2231/agenthail/internal/claudehooks"
	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

type claudeHookInput struct {
	SessionID string `json:"session_id"`
	Event     string `json:"hook_event_name"`
	Source    string `json:"source"`
	Prompt    string `json:"prompt"`
	PromptID  string `json:"prompt_id"`
	TurnID    string `json:"turn_id"`
	// Set by the Claude host to the uuid of the message Claude took.
	MessageUUID string `json:"agenthail_message_uuid"`
	// Set by the Claude host to whether the conversation has its agenthail MCP server.
	AgenthailTools string `json:"agenthail_tools"`
}

const hostToolsAbsent = "absent"

// sessionContext is what the session-context hook adds to a Claude or Codex
// session: its card once per start, then one line each time the card changes.
// Copies of the hook can run at once, from several config roots or from both
// a host and the person's settings, so each start and each change is claimed
// in the registry and only the claimant prints. Every failure prints nothing,
// so the hook never stands in a session's way.
func (a *App) sessionContext(input io.Reader, kind surface.SurfaceKind, parent int, now time.Time) map[string]any {
	var hook claudeHookInput
	if json.NewDecoder(io.LimitReader(input, claudeHookInputLimit)).Decode(&hook) != nil || hook.SessionID == "" {
		return nil
	}
	if hook.Event != claudehooks.Start.Event && hook.Event != claudehooks.PromptSubmit.Event {
		return nil
	}
	ctx, cancel, err := a.deadlineContext(claudeSessionContextLimit)
	if err != nil {
		return nil
	}
	defer cancel()
	store, err := a.openRegistry()
	if err != nil || store == nil {
		return nil
	}
	session, err := store.Session(hook.SessionID)
	if err != nil {
		// Codex runs the hook inside the app-server that holds the thread
		// and runs it for every thread, codex exec and review threads
		// included, so a thread the registry doesn't know gets nothing
		// rather than a lookup through Codex.
		if kind != surface.KindClaude {
			return nil
		}
		if session, _, err = a.resolveLocalTarget(ctx, string(kind)+":"+hook.SessionID); err != nil {
			return nil
		}
	}
	// A Claude starting has no row yet when its first hook runs, so the process's own entrypoint wins.
	if kind == surface.KindClaude && !claudeHostedConversation(hook.SessionID) {
		if scripted, err := store.ScriptedRun(session.ID, os.Getenv(claudeEntrypointEnv), string(session.RuntimeKind)); err == nil && scripted {
			return nil
		}
	}
	if hook.Event == claudehooks.PromptSubmit.Event {
		_ = store.OpenTurn(session.ID, now)
	}
	sources := a.cardSources()
	if hook.AgenthailTools == hostToolsAbsent {
		sources.MCP = nil
	}
	card, err := sources.For(ctx, *session)
	if err != nil {
		return nil
	}
	text, rules := "", ""
	var ledgerContext string
	switch {
	case kind == surface.KindCodex && card.EndsTurns:
		// The daemon gives a Codex thread on the server it gave it its
		// card with the turns it starts.
		if hook.Event == claudehooks.Start.Event {
			ledgerContext = a.ledgerStartContext(ctx, session.ID, card.MCP)
		}
	case hook.Event == claudehooks.Start.Event:
		claimed, err := store.ClaimSessionStart(session.ID, fmt.Sprintf("%s:%d", hook.Source, parent), card.Fingerprint(), now)
		if err == nil && claimed {
			text = agentcard.Render(card)
			ledgerContext = a.ledgerStartContext(ctx, session.ID, card.MCP)
			rules = startRules(store, sources, card, hook.Source)
		}
	default:
		change, err := store.ClaimContextChange(session.ID, card.Fingerprint(), now)
		switch {
		case err != nil:
		case change == registry.ContextNew:
			// No start hook has run for this session: Claude's settings may lack
			// Agenthail's, and an SDK host's start callbacks run only after a
			// compaction.
			text = agentcard.Render(card)
			ledgerContext = a.ledgerStartContext(ctx, session.ID, card.MCP)
			rules = startRules(store, sources, card, claudehooks.SourceStartup)
		case change == registry.ContextChanged:
			text = agentcard.RenderChange(card)
		}
		if err == nil && change != registry.ContextNew {
			rules = changedRules(store, sources, card)
		}
	}
	if hook.PromptID == "" {
		hook.PromptID = hook.TurnID
	}
	captured := ""
	if hook.Event == claudehooks.PromptSubmit.Event && hook.Prompt != "" && hook.PromptID != "" && session.Cwd != "" {
		captured = a.captureTerminalUtterance(ctx, session, hook)
	}
	backlog := ""
	if _, coordinates, err := store.CoordinatorOfSession(session.ID); hook.Event == claudehooks.PromptSubmit.Event && err == nil && coordinates {
		backlog = a.backlogLine(ctx, session.ID)
	}

	combined := ""
	for _, part := range []string{text, rules, ledgerContext, captured, backlog} {
		if part == "" {
			continue
		}
		if combined != "" {
			combined += "\n\n"
		}
		combined += part
	}
	if combined == "" {
		return nil
	}
	return map[string]any{"hookSpecificOutput": map[string]any{"hookEventName": hook.Event, "additionalContext": combined}}
}

// startRules gives a starting session its project's rules. A compaction or a
// clear leaves the conversation without them, so it hears them again; a
// resume, or a fork that starts with its parent's history, already holds what
// it was given and hears them only if they changed.
func startRules(store *registry.Registry, sources agentcard.Sources, card agentcard.Card, source string) string {
	rules, err := sources.Rules(card.Project)
	if err != nil {
		return ""
	}
	previous, inherited, err := store.RulesGiven(card.Session)
	if err != nil {
		return ""
	}
	mark := rules.Mark()
	if source == claudehooks.SourceResume && previous != "" || source == claudehooks.SourceStartup && inherited {
		if previous == mark {
			_, _ = store.ClaimRulesGiven(card.Session, previous, mark)
			return ""
		}
		if claimed, err := store.ClaimRulesGiven(card.Session, previous, mark); err != nil || !claimed {
			return ""
		}
		return agentcard.RenderRules(rules, true)
	}
	if _, err := store.ClaimRulesGiven(card.Session, previous, mark); err != nil {
		return ""
	}
	return agentcard.RenderRules(rules, false)
}

// changedRules tells a running session its project's rules changed since it
// was given them, once.
func changedRules(store *registry.Registry, sources agentcard.Sources, card agentcard.Card) string {
	rules, err := sources.Rules(card.Project)
	if err != nil {
		return ""
	}
	previous, _, err := store.RulesGiven(card.Session)
	mark := rules.Mark()
	if err != nil || previous == mark {
		return ""
	}
	if claimed, err := store.ClaimRulesGiven(card.Session, previous, mark); err != nil || !claimed {
		return ""
	}
	return agentcard.RenderRules(rules, previous != "")
}

func (a *App) captureTerminalUtterance(ctx context.Context, session *surface.Session, hook claudeHookInput) string {
	var client *daemonAPIClient
	var err error
	if a.daemonAPIOverride != nil {
		client, err = a.daemonAPIOverride()
	} else {
		client, err = newDaemonAPIClient()
	}
	if err != nil {
		return ""
	}
	body, status, err := client.call(ctx, http.MethodPost, "/api/v1/ledger/capture", nil, map[string]string{
		"sessionId":   session.ID,
		"promptId":    hook.PromptID,
		"prompt":      hook.Prompt,
		"messageUuid": hook.MessageUUID,
	}, nil)
	if err != nil || status != http.StatusOK {
		return ""
	}
	var result struct {
		Captured    bool   `json:"captured"`
		Attach      bool   `json:"attach"`
		ProjectKey  string `json:"projectKey"`
		Provisional int    `json:"provisional"`
	}
	if json.Unmarshal(body, &result) != nil || !result.Captured || !result.Attach {
		return ""
	}
	return ledger.ProvisionalNote(result.ProjectKey, result.Provisional)
}
