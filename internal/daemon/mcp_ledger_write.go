package daemon

import (
	"bytes"
	"context"
	"encoding/json"
	"net/http"
	"strings"

	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/surface"
)

type mcpLedgerWriteInput struct {
	mcpWrite
	Op      string         `json:"op" jsonschema:"attach, clause, question, work or phases: the same operations as agenthail ledger attach, clause, question, work and phases."`
	Project string         `json:"project,omitempty" jsonschema:"a project by name or id, as agenthail_projects lists them; yours by default, required when you are in none"`
	Request map[string]any `json:"request" jsonschema:"The operation's fields, as the CLI sends them; your project and session are filled in for you. Unknown keys are refused. A work add nests type, priority, description, acceptance, labels, from and parent under fields (fields.type), and answers with the closest past items; an add that may repeat one is not added until it is sent again with confirmNew: true; an edit nests text, type, priority, description, acceptance, addLabels, removeLabels and parent (empty to clear) under change; undep drops a dependsOn; a handoff (and a park) nests done, remaining, decisions and uncertain, each a list, under handoff, plus to: a session that then holds it; a park nests kind (usage, idea, later, person) and its fields under park, as the CLI sends them; a takeover nests then (release, submit or done) and force under takeover; proof nests op (add|replace|remove), step {id, title, expected, observed, outcome, revision, attachments [{title, url}]}, base (the step's version) and operationId (defaults to clientRequestId). scope (itemId) nests sections {name: text} and assumptions [{claim, check, kill}] and drop [assumption ids] under scope: what a feature, ui-change, bug, research or model-run item must map out before submit; the item's read lists what is missing. procedure (lead, asLead) takes fields.type and procedure [section names] this project adds to that type. attach also takes fragments, a list of attaches recorded in one call, each on its own. phases takes labels: {phase key: name}, empty restores the default. review-pass (itemId, reason) is for the project's lead: it hands an in_review item to the person for review. submit and brief take brief {changed, see, checked}: in plain words, what changed for the person, how they see it, what was checked live and how. approve takes itemIds, one utterance for all. approve and reject take submits {itemId: n}, each item's submit as you read it, and are refused once one moved on. The lead, or a session it started, sets asLead for a brief or proof on an in_review item it does not hold, and to approve asked work for the person, which needs a brief and a passing proof step from a live check this round. The lead itself also approves or rejects an item it holds with asLead. A feature (add with fields.type feature) is a one-line goal; approving it approves its in-review items on its own brief and live check; an edit with itemIds and change.parent moves several items under it."`
}

func (d *Daemon) mcpLedgerWrite(ctx context.Context, caller *mcpCaller, input mcpLedgerWriteInput) (any, error) {
	if !caller.has("ledger.write") {
		return nil, refuse("capability_missing", "Writing the ledger needs ledger.write.")
	}
	projectKey, err := d.callerLedgerKey(caller, input.Project)
	if err != nil {
		return nil, err
	}
	handlers := map[string]http.HandlerFunc{"attach": d.apiLedgerAttachHandler, "clause": d.apiLedgerClauseHandler, "question": d.apiLedgerQuestionHandler, "work": d.apiLedgerWorkHandler, "phases": d.apiLedgerPhasesHandler}
	op := strings.TrimSpace(input.Op)
	handler, ok := handlers[op]
	if !ok {
		return nil, refuse("invalid", "op is attach, clause, question, work or phases.")
	}
	request := input.Request
	if request == nil {
		request = map[string]any{}
	}
	if owner, _ := request["owner"].(string); strings.TrimSpace(owner) != "" {
		return nil, refuse("invalid", "Ledger ownership is set by the person, not over MCP.")
	}
	if caller.extension != "" && caller.role == nil {
		if err := extensionLedgerWriteRefusal(op, request); err != nil {
			return nil, err
		}
	}
	request["projectKey"], request["sessionId"] = projectKey, caller.session.ID
	action, _ := request["action"].(string)
	itemID, _ := request["itemId"].(string)
	if proof, ok := request["proof"].(map[string]any); ok && op == "work" && ledger.WorkAction(action) == ledger.WorkProof {
		if id, _ := proof["operationId"].(string); strings.TrimSpace(id) == "" {
			proof["operationId"] = strings.TrimSpace(input.ClientRequestID)
		}
	}
	caller.remoteChange = strings.Join(strings.Fields(strings.Join([]string{op, action, itemID, "in " + projectKey}, " ")), " ")
	notice := ""
	if utterance, _ := request["utteranceId"].(string); op == "work" && ledger.WorkAction(action) == ledger.WorkTakeover && strings.TrimSpace(utterance) == "" {
		if notice, err = d.takeoverScope(caller, itemID); err != nil {
			return nil, err
		}
	}
	key, err := input.key("agenthail_ledger_write")
	if err != nil {
		return nil, err
	}
	body, err := json.Marshal(request)
	if err != nil {
		return nil, err
	}
	var held pendingPins
	var refusal *mcpRefusal
	if op == "question" {
		var asked struct {
			Views []ledger.ViewPin `json:"views"`
		}
		if json.Unmarshal(body, &asked) == nil && len(asked.Views) > 0 {
			if held, refusal = d.holdViews(asked.Views); refusal != nil {
				return nil, refusal
			}
		}
	}
	call, err := http.NewRequestWithContext(sessionPrincipal(caller.session.ID).context(ctx), http.MethodPost, "/api/v1/ledger/"+op, bytes.NewReader(body))
	if err != nil {
		return nil, err
	}
	call.Header.Set(actionIdempotencyHeader, key)
	recorder := newActionRecorder()
	d.ledgerWriteRoute(handler)(recorder, call)
	result, refusal := mcpActionOutcome(recorder.reply())
	d.recordMCPWrite(caller, "agenthail_ledger_write", "", input.ClientRequestID, refusal)
	if refusal != nil {
		d.releaseViews(held)
		return nil, refusal
	}
	d.noticeAfter(ctx, caller, notice, nil)
	if op == "question" {
		var q ledger.Question
		if json.Unmarshal(result, &q) == nil && q.Decides != "" {
			d.pinDecisionViews(projectKey, q, held)
			d.wakeLedgerAsks(projectKey)
		} else {
			d.releaseViews(held)
		}
	}
	if op == "work" {
		result = withoutTimelines(result)
	}
	if op == "work" && ledger.WorkAction(action) == ledger.WorkClaim {
		result = withToolGuidance(result)
	}
	if op == "work" && ledger.WorkAction(action).AttachCheckpoint() {
		return d.withLedgerCheckpoint(caller.session, result), nil
	}
	return result, nil
}

func (d *Daemon) withLedgerCheckpoint(session surface.Session, result json.RawMessage) json.RawMessage {
	text, err := d.ledgerCheckpoint(session)
	if err != nil {
		d.log.Printf("ledger checkpoint for %s: %s", session.ID, err)
		return result
	}
	var fields map[string]any
	if text == "" || json.Unmarshal(result, &fields) != nil {
		return result
	}
	fields["ledgerCheckpoint"] = text
	merged, err := json.Marshal(fields)
	if err != nil {
		return result
	}
	return merged
}

// withoutTimelines drops each item's timeline from a work reply: it grows with
// every log and would push the reply past the MCP limit after the write is
// made. The item view reads it.
func withoutTimelines(result json.RawMessage) json.RawMessage {
	var fields map[string]json.RawMessage
	if json.Unmarshal(result, &fields) != nil {
		return result
	}
	strip := func(raw json.RawMessage) json.RawMessage {
		var item map[string]json.RawMessage
		if json.Unmarshal(raw, &item) != nil {
			return raw
		}
		delete(item, "timeline")
		out, _ := json.Marshal(item)
		return out
	}
	if raw, ok := fields["item"]; ok {
		fields["item"] = strip(raw)
	}
	if raw, ok := fields["items"]; ok {
		var items []json.RawMessage
		if json.Unmarshal(raw, &items) == nil {
			for index := range items {
				items[index] = strip(items[index])
			}
			fields["items"], _ = json.Marshal(items)
		}
	}
	out, err := json.Marshal(fields)
	if err != nil {
		return result
	}
	return out
}

func withToolGuidance(result json.RawMessage) json.RawMessage {
	var claimed ledger.WorkResult
	if json.Unmarshal(result, &claimed) != nil || claimed.Guidance == "" {
		return result
	}
	var fields map[string]any
	if json.Unmarshal(result, &fields) != nil {
		return result
	}
	fields["guidance"] = ledger.HolderGuidance(claimed.Item.ID, true)
	out, err := json.Marshal(fields)
	if err != nil {
		return result
	}
	return out
}
