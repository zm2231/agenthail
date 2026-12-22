package daemon

import (
	"context"
	"encoding/json"
	"strings"

	"github.com/zm2231/agenthail/internal/registry"
)

type mcpRequestHashKey struct{}

func mcpRequestHashesFrom(ctx context.Context) requestHashes {
	hashes, _ := ctx.Value(mcpRequestHashKey{}).(requestHashes)
	return hashes
}

func (w mcpWrite) writeRequest() mcpWrite { return w }

func mcpWriteIdentity(input any) ([]byte, error) {
	encoded, err := json.Marshal(input)
	if err != nil {
		return nil, err
	}
	var fields map[string]any
	if err := json.Unmarshal(encoded, &fields); err != nil {
		return nil, err
	}
	if id, ok := fields["clientRequestId"].(string); ok {
		fields["clientRequestId"] = strings.TrimSpace(id)
	}
	return json.Marshal(fields)
}

type mcpReplay struct {
	done   bool
	result json.RawMessage
	err    error
}

// A retry must find its receipt before any role or scope check, since those can change between the first call and the retry.
func (d *Daemon) replayMCPWrite(ctx context.Context, caller *mcpCaller, tool string, input any) (context.Context, mcpReplay) {
	write, ok := input.(interface{ writeRequest() mcpWrite })
	if !ok {
		return ctx, mcpReplay{}
	}
	key, err := write.writeRequest().key(tool)
	if err != nil || key == "" {
		return ctx, mcpReplay{}
	}
	encoded, err := mcpWriteIdentity(input)
	if err != nil {
		return ctx, mcpReplay{done: true, err: err}
	}
	hashes := mcpRequestHashes(tool, encoded)
	ctx = context.WithValue(ctx, mcpRequestHashKey{}, hashes)
	receipt, found, matches, err := d.actionRuns.current(d.Registry, sessionPrincipal(caller.session.ID).ID, key, hashes, encoded)
	if err != nil {
		return ctx, mcpReplay{done: true, err: err}
	}
	if !found {
		return ctx, mcpReplay{}
	}
	if !matches {
		return ctx, mcpReplay{done: true, err: refuse("idempotency_conflict", "This clientRequestId was already used for a different request; choose a new one.")}
	}
	switch receipt.Status {
	case registry.ActionReceiptRetry:
		return ctx, mcpReplay{}
	case registry.ActionReceiptPending:
		return ctx, mcpReplay{done: true, err: mcpUnknownOutcome()}
	}
	var stored actionReplay
	if err := json.Unmarshal(receipt.Receipt, &stored); err != nil {
		return ctx, mcpReplay{done: true, err: err}
	}
	result, refusal := mcpActionOutcome(actionReply{Status: stored.Status, Header: stored.Headers, Body: stored.Body})
	if refusal != nil {
		return ctx, mcpReplay{done: true, err: refusal}
	}
	return ctx, mcpReplay{done: true, result: result}
}

type mcpStoredRefusal struct {
	Refusal *mcpRefusal `json:"mcpRefusal"`
}
