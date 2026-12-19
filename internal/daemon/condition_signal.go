package daemon

import (
	"context"
	"encoding/json"
	"fmt"
	"maps"
	"net/http"
	"strings"
	"sync"
	"time"

	"github.com/google/uuid"
	"github.com/zm2231/agenthail/internal/broadcast"
	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
)

const conditionSignalAction = "condition-signal"

// doConditionSignal records a named condition's signal and wakes every session of the project waiting on it, on this
// host and, when the signal starts here, on each host of the project, which holds the signal until it hears it.
func (d *Daemon) doConditionSignal(ctx context.Context, _ principal, request dashboardActionRequest) (actionResult, error) {
	name := registry.NormalCondition(request.Condition)
	if name == "" || strings.TrimSpace(request.Message) == "" {
		return actionResult{}, invalidRequest("condition and message are required")
	}
	_, fromHost := requestingHost(ctx)
	switch {
	case fromHost:
		if err := channelDeliverScope(request); err != nil {
			return actionResult{}, err
		}
	case strings.TrimSpace(request.ProjectID) != "":
		project, err := broadcast.FindProject(d.Registry, request.ProjectID)
		if err != nil {
			return actionResult{}, actionFailed(http.StatusNotFound, "not_found", err.Error())
		}
		request.ProjectID = project.ID
	default:
		request.ProjectID = d.sourceProjectID(request.SourceSessionID)
	}
	if request.ProjectID == "" {
		return actionResult{}, invalidRequest("say which project's condition this is with projectId, or signal from a session in a project")
	}
	at := request.SentAt
	if at.IsZero() {
		at = time.Now()
	}
	signal := registry.ConditionSignal{ProjectID: request.ProjectID, Name: name, At: at, By: request.SourceSessionID, Message: request.Message}
	if err := d.Registry.SignalCondition(signal); err != nil {
		return actionResult{}, actionFailed(http.StatusInternalServerError, "registry_error", err.Error())
	}
	woken := d.wakeConditionWaits(signal, time.Now())
	var legs []channelHostLeg
	if !fromHost {
		remote, held := d.conditionHostLegs(ctx, signal, request.SourceSessionID)
		woken, legs = append(woken, remote...), held
	}
	result := map[string]any{"ok": true, "condition": name, "recipients": woken, "woken": len(woken)}
	if len(legs) > 0 {
		result["hosts"] = legs
	}
	return actionOK(result), nil
}

// wakeConditionWaits fires the waits of this host's sessions on the signaled condition, and names those it woke.
func (d *Daemon) wakeConditionWaits(signal registry.ConditionSignal, now time.Time) []broadcast.Recipient {
	waits, err := d.localEventWaits()
	if err != nil {
		d.log.Printf("condition %q: read the waits on it: %s", signal.Name, err)
		return nil
	}
	var woken []broadcast.Recipient
	for _, end := range waits {
		event := end.Event
		if event.Kind != registry.WaitEventCondition || event.Project != signal.ProjectID || event.Condition != signal.Name || !signal.At.After(event.Signaled) {
			continue
		}
		fired, err := d.Registry.FireEventWait(end.SessionID, end.StartedAt, now, conditionSignaledMessage(d.resolveDisplay(signal.By), signal), eventWaitKey(end))
		if err != nil {
			d.log.Printf("condition %q: wake %s: %s", signal.Name, d.resolveDisplay(end.SessionID), err)
			continue
		}
		if fired {
			woken = append(woken, broadcast.Recipient{SessionID: end.SessionID, HostID: d.hostIdentity().ID, Outcome: "woken"})
		}
	}
	return woken
}

func (d *Daemon) conditionHostLegs(ctx context.Context, signal registry.ConditionSignal, source string) ([]broadcast.Recipient, []channelHostLeg) {
	hostIDs, err := d.channelProjectHosts(signal.ProjectID)
	if err != nil {
		return nil, []channelHostLeg{{State: channelLegRefused, Detail: err.Error()}}
	}
	if len(hostIDs) == 0 {
		return nil, nil
	}
	base := actionKey(ctx)
	if base == "" {
		base = "condition-" + uuid.NewString()
	}
	template := map[string]any{"action": conditionSignalAction, "projectId": signal.ProjectID, "condition": signal.Name, "message": signal.Message, "sentAt": signal.At.UTC().Format(time.RFC3339Nano)}
	if source != "" {
		template["sourceSessionId"] = source
		if project := d.sourceProjectID(source); project != "" {
			template["sourceProjectId"] = project
		}
	}
	target := broadcast.Target{ProjectID: signal.ProjectID, Name: fmt.Sprintf("condition %q", signal.Name)}
	legs := make([]channelHostLeg, len(hostIDs))
	answers := make([][]broadcast.Recipient, len(hostIDs))
	var wg sync.WaitGroup
	for index, hostID := range hostIDs {
		wg.Go(func() {
			answers[index], legs[index] = d.channelHostLeg(ctx, hostID, hostActionKey(base, hostID), maps.Clone(template), target)
		})
	}
	wg.Wait()
	var woken []broadcast.Recipient
	for index, answer := range answers {
		for _, recipient := range answer {
			if recipient.HostID == "" {
				recipient.HostID = hostIDs[index]
			}
			if _, _, remote := hosts.Split(recipient.SessionID); !remote {
				recipient.SessionID = hosts.Qualify(recipient.HostID, recipient.SessionID)
			}
			woken = append(woken, recipient)
		}
	}
	return woken, legs
}

type mcpConditionSignalResult struct {
	Condition string `json:"condition"`
	Woken     int    `json:"woken"`
}

func (d *Daemon) mcpSignalCondition(ctx context.Context, caller *mcpCaller, input mcpSendInput) (any, error) {
	name := registry.NormalCondition(input.Condition)
	if name == "" {
		return nil, refuse("invalid", `condition is a name, such as "forge free".`)
	}
	project, err := d.sessionProject(caller.session)
	if err != nil {
		return nil, err
	}
	if project == nil {
		return nil, refuse("invalid", "A condition is signaled within a project, and this session is in none.")
	}
	result, err := d.mcpAction(ctx, caller, "agenthail_send", input.mcpWrite, dashboardActionRequest{Action: conditionSignalAction, ProjectID: project.ID, Condition: name, Message: input.Message, SourceSessionID: caller.session.ID})
	if err != nil {
		return nil, err
	}
	var outcome mcpConditionSignalResult
	if err := json.Unmarshal(result, &outcome); err != nil {
		return nil, err
	}
	return map[string]any{"ok": true, "result": outcome, "then": fmt.Sprintf("Signaled %q: it woke %d waiting session(s); any that wait on it later wait for the next signal.", name, outcome.Woken)}, nil
}
