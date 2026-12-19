package daemon

import (
	"context"
	"fmt"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/zm2231/agenthail/internal/registry"
)

type mcpEndTurnInput struct {
	Headline   string         `json:"headline"`
	Next       []string       `json:"next,omitempty" jsonschema:"Up to 3 follow-ups."`
	WaitingOn  string         `json:"waitingOn,omitempty" jsonschema:"Only if the work stops until someone acts: what must happen, in 120 characters. Not a status update or a question already asked. For a choice, use agenthail_ask; for an event no one has to act on, until."`
	WaitingFor string         `json:"waitingFor,omitempty" jsonschema:"Who must act: lead (your default if you have one), person, or a session's @alias or id."`
	Item       string         `json:"item,omitempty" jsonschema:"The item it holds up; default your one in progress."`
	Until      *mcpUntilInput `json:"until,omitempty" jsonschema:"For an event no one acts on, or a time to sleep until, instead of waitingOn: you get one message when it happens, and no one is asked or reminded."`
}

const waitingOnRunes = 120

func (d *Daemon) mcpEndTurn(ctx context.Context, caller *mcpCaller, input mcpEndTurnInput) (any, error) {
	headline, next, refusal := endTurnLines(input)
	if refusal != nil {
		return nil, refusal
	}
	session := caller.session
	end := registry.TurnEnd{SessionID: session.ID, Headline: headline, Next: next, Source: registry.TurnSourceTool, WaitingOn: oneLine(input.WaitingOn)}
	item := strings.TrimSpace(input.Item)
	note := ""
	switch {
	case utf8.RuneCountInString(end.WaitingOn) > waitingOnRunes:
		return nil, refuse("invalid", fmt.Sprintf("waitingOn is at most %d characters: say in one line what has to happen.", waitingOnRunes))
	case end.WaitingOn == "" && item != "":
		return nil, refuse("invalid", "item names the work a wait holds up; give waitingOn with it, or leave both out.")
	case end.WaitingOn == "" && strings.TrimSpace(input.WaitingFor) != "":
		return nil, refuse("invalid", "waitingFor says who must act on waitingOn; give waitingOn with it, or leave both out.")
	case input.Until != nil && end.WaitingOn != "":
		return nil, refuse("invalid", "Give waitingOn when someone must act, or until when the work waits on an event, not both.")
	case input.Until != nil:
		event, err := d.waitEventFor(ctx, caller, *input.Until, time.Now())
		if err != nil {
			return nil, err
		}
		if refusal := d.signaledThisTurn(session.ID, event); refusal != nil {
			return nil, refusal
		}
		end.Event = event
	case end.WaitingOn != "":
		waitingFor, err := d.waitingFor(ctx, caller, input.WaitingFor)
		if err != nil {
			return nil, err
		}
		work, why, refusal := d.linkedWork(session, item)
		if refusal != nil {
			return nil, refusal
		}
		end.WaitingFor, end.WorkItem, end.LedgerKey, note = waitingFor, work.item.ID, work.key, why
	}
	runtime, _, err := d.Registry.RuntimeState(session.ID)
	if err != nil {
		return nil, err
	}
	if _, err := d.Registry.EndTurn(end, runtime.ActiveTurnID, time.Now()); err != nil {
		return nil, err
	}
	d.requestCatalogDiscovery()
	d.publishEvent("state.changed", session.ID, map[string]string{"source": "end-turn"})
	then := endTurnThen
	if feedback := headlineFeedback(headline); feedback != "" {
		then = feedback
	}
	reply := map[string]any{"ok": true, "then": then}
	if note != "" {
		reply["note"] = note
	}
	return reply, nil
}

// waitingFor is who a wait is on as stored: registry.WaitForLead, a session id, or empty for the person. A session with a
// hearer waits on it unless it says otherwise; one with none waits on the person and cannot name a lead.
func (d *Daemon) waitingFor(ctx context.Context, caller *mcpCaller, said string) (string, error) {
	said = strings.TrimSpace(said)
	leads, err := d.loadLeadDirectory()
	if err != nil {
		return "", err
	}
	_, led := leads.firstHearerOf(caller.session.ID, caller.project)
	switch strings.ToLower(said) {
	case "":
		if led {
			return registry.WaitForLead, nil
		}
		return "", nil
	case "person":
		return "", nil
	case registry.WaitForLead:
		if !led {
			return "", refuse("invalid", "You have no lead or session that started you: say person, or name the session that must act.")
		}
		return registry.WaitForLead, nil
	}
	session, remote, err := d.mcpTargets(caller).Resolve(ctx, said)
	if err != nil {
		return "", err
	}
	var id string
	if remote != nil {
		id = remote.ID
	} else {
		id = session.ID
	}
	if id == caller.session.ID {
		return "", refuse("invalid", "waitingFor names you: say who else must act.")
	}
	return id, nil
}

const endTurnThen = "Turn recorded. Now write your reply to the person as your final message, and call no more tools."

const endTurnStoredRunes = 1000

func endTurnLines(input mcpEndTurnInput) (string, []string, *mcpRefusal) {
	headline := clipRunes(oneLine(input.Headline), endTurnStoredRunes)
	if headline == "" {
		return "", nil, refuse("invalid", "headline is required.")
	}
	var next []string
	for _, item := range input.Next {
		if item = clipRunes(oneLine(item), endTurnStoredRunes); item != "" && len(next) < 3 {
			next = append(next, item)
		}
	}
	return headline, next, nil
}

func oneLine(text string) string { return strings.Join(strings.Fields(text), " ") }

func clipRunes(text string, limit int) string {
	if utf8.RuneCountInString(text) <= limit {
		return text
	}
	return string([]rune(text)[:limit])
}

// signaledThisTurn refuses a wait on a condition signaled since the session's last turn ended, unless that turn's wait
// on it was what the signal woke: a signal reaches only the waits that stand when it comes, so waiting for the next one
// would miss it.
func (d *Daemon) signaledThisTurn(sessionID string, event *registry.WaitEvent) *mcpRefusal {
	if event.Kind != registry.WaitEventCondition || event.Signaled.IsZero() {
		return nil
	}
	last, found, err := d.Registry.LastCompletedTurnEnd(sessionID)
	if err != nil || !found || !event.Signaled.After(last.EndedAt) {
		return nil
	}
	if last.Event != nil && last.Event.Kind == registry.WaitEventCondition && last.Event.Condition == event.Condition && !last.EventFired.Before(event.Signaled) {
		return nil
	}
	signal, _, err := d.Registry.Condition(event.Project, event.Condition)
	if err != nil {
		return nil
	}
	message := fmt.Sprintf("%q was signaled at %s by %s, since your last turn ended, so there is nothing to wait for: carry on.", signal.Name, signal.At.UTC().Format("15:04 UTC"), d.resolveDisplay(signal.By))
	if signal.Message != "" {
		message += " It said: " + signal.Message
	}
	return refuse("invalid", message)
}
