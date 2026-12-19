package daemon

import (
	"context"
	"strings"

	"github.com/zm2231/agenthail/internal/surface"
)

type actionOperation func(*Daemon, context.Context, principal, dashboardActionRequest) (actionResult, error)

var typedActions = map[string]actionOperation{
	"lead-replacement-ack": (*Daemon).doLeadReplacementAck,
	"decision-comment":     (*Daemon).doDecisionComment,
	"queue-cancel":         (*Daemon).doQueueCancel,
	"queue-clear":          (*Daemon).doQueueClear,
	"channel-create":       (*Daemon).doChannelCreate,
	"channel-delete":       (*Daemon).doChannelDelete,
	"channel-send":         (*Daemon).doChannelSend,
	"channel-deliver":      (*Daemon).doChannelDeliver,
	"condition-signal":     (*Daemon).doConditionSignal,
	"wakeup":               (*Daemon).doWakeup,
	"channel-rename":       (*Daemon).doChannelRename,
	"channel-add":          (*Daemon).doChannelMembership,
	"channel-remove":       (*Daemon).doChannelMembership,
	"relay-add":            (*Daemon).doRelayAdd,
	"relay-remove":         (*Daemon).doRelayRemove,
	"relay-pause":          (*Daemon).doRelayPause,
	"relay-resume":         (*Daemon).doRelayResume,
	"relay-edit":           (*Daemon).doRelayEdit,
	"session-create":       (*Daemon).doSessionCreate,
	"notion-create":        (*Daemon).doNotionCreate,
	"codex-launch":         (*Daemon).doCodexLaunch,
	"runtime-ensure":       (*Daemon).doRuntimeEnsure,
	"limit-release":        (*Daemon).doLimitRelease,
	"claude-pool":          (*Daemon).doClaudePool,
}

func (d *Daemon) dispatchAction(ctx context.Context, p principal, request dashboardActionRequest) (actionResult, error) {
	if len(request.Attachments) > 0 && request.Action != "send" {
		return actionResult{}, invalidRequest("attachments are only accepted with send")
	}
	if !request.LaunchSettings.Empty() && request.Action != "session-create" {
		return actionResult{}, invalidRequest(surface.ErrTurnSettingsOnSend.Error())
	}
	if strings.HasPrefix(request.Action, "project-") {
		return d.doProjectAction(ctx, p, projectRequest{Action: request.Action, ProjectID: request.ProjectID, Path: request.Path, Title: request.Title, Survivor: request.Survivor, Setting: request.Setting, Value: request.Value, Surface: request.Surface, Proxy: request.Proxy, Host: request.Host, Join: request.Join, JoinKey: request.JoinKey, LedgerOwner: request.LedgerOwner, Check: request.Check, SourceSessionID: request.SourceSessionID})
	}
	if strings.HasPrefix(request.Action, "coordinator-") {
		return d.doCoordinatorAction(ctx, p, coordinatorRequest{Action: request.Action, SessionID: request.SessionID, SourceSessionID: request.SourceSessionID, ProjectID: request.ProjectID, Project: request.Project, Name: request.Name, Surface: request.Surface, Cwd: request.Cwd, Path: request.Path, Model: request.Model, PermissionMode: request.PermissionMode, Instructions: request.Instructions, Replace: request.Replace, ChangedAt: request.ChangedAt, ChangedBy: request.ChangedBy, Message: request.Message, Author: request.Author, PersonName: request.PersonName, TurnOptions: request.TurnOptions, NoQueue: request.NoQueue, BusyDelivery: request.BusyDelivery})
	}
	if request.Action == "dismiss-decision" {
		return d.doDismissDecision(ctx, p, request)
	}
	if request.Action == workReviewAction {
		return d.doWorkReview(ctx, p, request)
	}
	if operation, typed := typedActions[request.Action]; typed {
		return operation(d, ctx, p, request)
	}
	return d.doSessionAction(ctx, p, request)
}
