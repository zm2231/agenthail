package daemon

import (
	"context"

	"github.com/zm2231/agenthail/internal/claudehooks"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/sessiontools"
	"github.com/zm2231/agenthail/internal/surface"
)

const agenthailActor = "agenthail"

func (d *Daemon) redirectHeldQuestion(ctx context.Context, ask registry.Ask) bool {
	if ask.WaitKind != surface.WaitingQuestion || !ask.Answerable {
		return false
	}
	session, err := d.Registry.Session(ask.SessionID)
	if err != nil || session == nil {
		return false
	}
	if session.RuntimeKind != surface.RuntimeCodexAppServer && session.RuntimeKind != surface.RuntimeCodexDesktop {
		return false
	}
	if !sessiontools.Has(d.Registry, *session, func() (string, error) {
		project, err := d.sessionProject(*session)
		if err != nil || project == nil {
			return "", err
		}
		return project.ID, nil
	}) {
		return false
	}
	request, open := d.permissionRequest(ctx, *session, ask)
	if !open || request.Tool != surface.CodexQuestionTool || len(request.Questions) == 0 || request.HidesAnswers() {
		return false
	}
	answers := make(map[string]string, len(request.Questions))
	for _, q := range request.Questions {
		answers[q.Question] = claudehooks.AskThroughAgenthail
	}
	adapter, err := d.adapters().For(session)
	if err != nil {
		return false
	}
	responder, err := d.permissionResponder(ctx, adapter, session, ask)
	if err != nil {
		return false
	}
	decision := surface.Decision{Behavior: "allow", Answers: answers}
	if _, err := d.applyPermission(ctx, adapter, responder, session, ask, decision, askAnswer(decision), registry.AskToPerson, agenthailActor); err != nil {
		d.log.Printf("send %s's question to agenthail_ask: %s", d.resolveDisplay(session.ID), err)
		return false
	}
	return true
}
