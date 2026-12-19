package daemon

import (
	"bytes"
	"context"
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"strings"

	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/views"
)

func decisionHolder(key, questionID string, revision int) string {
	return fmt.Sprintf("decision:%s:%s@%d", key, questionID, revision)
}

func (d *Daemon) decisionViews(session surface.Session, names []string) ([]ledger.ViewPin, *mcpRefusal) {
	var pins []ledger.ViewPin
	for _, name := range names {
		name = strings.TrimSpace(name)
		if name == "" {
			continue
		}
		view, _, err := d.views.Get(session.ID, name)
		if err != nil {
			return nil, refuse("invalid", fmt.Sprintf("this conversation has no view named %q; show it with agenthail_view first, then name it here", name))
		}
		pins = append(pins, ledger.ViewPin{SessionID: session.ID, Name: name, Version: view.Version})
	}
	return pins, nil
}

type pendingPins struct {
	holder string
	pins   []ledger.ViewPin
}

func (d *Daemon) localPin(pin ledger.ViewPin) bool {
	host, err := d.Registry.SessionHost(pin.SessionID)
	return err == nil && host == ""
}

func (d *Daemon) holdViews(pins []ledger.ViewPin) (pendingPins, *mcpRefusal) {
	var nonce [8]byte
	if _, err := rand.Read(nonce[:]); err != nil {
		return pendingPins{}, refuse("internal_error", err.Error())
	}
	held := pendingPins{holder: "decision-pending:" + hex.EncodeToString(nonce[:])}
	for _, pin := range pins {
		if !d.localPin(pin) {
			d.releaseViews(held)
			return pendingPins{}, refuse("invalid", fmt.Sprintf("view %q belongs to a session on another computer or none; a decision rests on views shown on this one", pin.Name))
		}
		if _, err := d.views.Pin(pin.SessionID, pin.Name, pin.Version, held.holder); err != nil {
			d.releaseViews(held)
			if errors.Is(err, views.ErrNotFound) {
				return pendingPins{}, refuse("invalid", fmt.Sprintf("view %q changed while you asked; ask again to show the version you mean", pin.Name))
			}
			return pendingPins{}, refuse("internal_error", fmt.Sprintf("keep view %q for the decision: %s", pin.Name, err))
		}
		held.pins = append(held.pins, pin)
	}
	return held, nil
}

func (d *Daemon) releaseViews(held pendingPins) {
	for _, pin := range held.pins {
		if err := d.views.Unpin(pin.SessionID, pin.Name, pin.Version, held.holder); err != nil {
			d.log.Printf("ledger decisions: release %s v%d: %s", pin.Name, pin.Version, err)
		}
	}
}

func (d *Daemon) pinDecisionViews(key string, q ledger.Question, held pendingPins) {
	holder := decisionHolder(key, q.ID, q.Revision)
	for _, pin := range held.pins {
		if _, err := d.views.Pin(pin.SessionID, pin.Name, pin.Version, holder); err != nil {
			d.log.Printf("ledger decisions: pin %s v%d for %s, kept under %s: %s", pin.Name, pin.Version, q.ID, held.holder, err)
			continue
		}
		if err := d.views.Unpin(pin.SessionID, pin.Name, pin.Version, held.holder); err != nil {
			d.log.Printf("ledger decisions: release %s v%d: %s", pin.Name, pin.Version, err)
		}
	}
}

func (d *Daemon) ledgerQuestionWrite(ctx context.Context, session surface.Session, request map[string]any) (ledger.Question, *mcpRefusal, error) {
	body, err := json.Marshal(request)
	if err != nil {
		return ledger.Question{}, nil, err
	}
	call, err := http.NewRequestWithContext(sessionPrincipal(session.ID).context(ctx), http.MethodPost, "/api/v1/ledger/question", bytes.NewReader(body))
	if err != nil {
		return ledger.Question{}, nil, err
	}
	recorder := newActionRecorder()
	d.ledgerWriteRoute(d.apiLedgerQuestionHandler)(recorder, call)
	result, refusal := mcpActionOutcome(recorder.reply())
	if refusal != nil {
		return ledger.Question{}, refusal, nil
	}
	var q ledger.Question
	if err := json.Unmarshal(result, &q); err != nil {
		return ledger.Question{}, nil, err
	}
	return q, nil, nil
}

func (d *Daemon) mcpDecide(ctx context.Context, caller *mcpCaller, input mcpAskInput) (any, error) {
	key, err := d.callerLedgerKey(caller, "")
	if err != nil {
		return nil, err
	}
	pins, refusal := d.decisionViews(caller.session, input.Views)
	if refusal != nil {
		return nil, refusal
	}
	request := map[string]any{"projectKey": key, "sessionId": caller.session.ID}
	if len(pins) > 0 {
		request["views"] = pins
	}
	if len(input.Questions) > 1 {
		return nil, refuse("invalid", "A decision is one question; ask the others as their own decisions.")
	}
	var question *askQuestionInput
	if len(input.Questions) == 1 {
		question = &input.Questions[0]
		options := make([]ledger.DecisionOption, 0, len(question.Options))
		for _, o := range question.Options {
			options = append(options, ledger.DecisionOption{Label: o.Label, Does: o.Does})
		}
		request["text"], request["options"] = question.Question, options
		if question.Recommended != nil && *question.Recommended >= 0 && *question.Recommended < len(options) {
			request["recommendation"] = options[*question.Recommended].Label
		}
	}
	if id := strings.TrimSpace(input.Revise); id != "" {
		request["action"], request["questionId"], request["changed"], request["answers"] = ledger.QuestionRevise, id, input.Changed, input.Answers
	} else {
		if question == nil {
			return nil, refuse("invalid", "A decision needs its question, its options and the recommended one.")
		}
		if _, ok := request["recommendation"]; !ok {
			return nil, refuse("invalid", "A decision needs recommended: the index of the option you recommend.")
		}
		work, _, workRefusal := d.linkedWork(caller.session, strings.TrimSpace(input.Item))
		if workRefusal != nil {
			return nil, workRefusal
		}
		to := ledger.ProjectTarget
		if work.item.ID != "" {
			to = work.item.ID
		}
		request["decides"], request["to"] = strings.TrimSpace(input.Decides), to
	}
	held, refusal := d.holdViews(pins)
	if refusal != nil {
		return nil, refusal
	}
	q, refusal, err := d.ledgerQuestionWrite(ctx, caller.session, request)
	if err != nil || refusal != nil {
		d.releaseViews(held)
		if err != nil {
			return nil, err
		}
		return nil, refusal
	}
	d.pinDecisionViews(key, q, held)
	d.wakeLedgerAsks(key)
	reply := map[string]any{"ok": true, "questionId": q.ID, "revision": q.Revision, "decider": q.Decider}
	if hearer, routed := d.askHearer(caller.session.ID); routed && q.Decider == ledger.DecidedByPerson {
		reply["routedTo"] = d.resolveDisplay(hearer.sessionID)
		reply["then"] = "Your lead reads it first and passes it to the person, or asks you to revise it. Keep working on anything it doesn't hold up."
	} else if q.Decider == ledger.DecidedByPerson {
		reply["routedTo"] = registry.AskToPerson
		reply["then"] = "It waits in the person's Decisions with its views. Keep working on anything it doesn't hold up."
	}
	return reply, nil
}
