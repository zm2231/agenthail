package codexsurface

import (
	"context"
	"slices"

	"github.com/zm2231/agenthail/internal/surface"
)

type codexSteeredInputs struct {
	turnID   string
	steerIDs []string
	read     bool
}

// completeSteeredInputs lists every input of the completed turn the
// observation names. A summary listing keeps only a turn's first user
// message, so a turn read that way has its items read once, and the clientIds
// of the inputs steered into it are kept per thread.
func (c *Codex) completeSteeredInputs(ctx context.Context, conn codexClient, threadID string, thread *codexThread, observation *surface.TurnObservation) error {
	index := slices.IndexFunc(thread.Turns, func(turn codexTurn) bool { return turn.ID == observation.CompletedTurnID })
	if index < 0 || !thread.Turns[index].Summary {
		return nil
	}
	turnID := observation.CompletedTurnID
	if steerIDs, ok := c.cachedSteeredInputs(threadID, turnID); ok {
		observation.InputTurnIDs = append([]string{turnID}, steerIDs...)
		return nil
	}
	items, err := c.listThreadItems(ctx, conn, threadID, turnID)
	if err != nil {
		return err
	}
	full := codexTurn{ID: turnID}
	for _, raw := range items {
		if item, _ := raw.(map[string]any); item["type"] == "userMessage" || item["type"] == "user" {
			full.takeUserMessage(item)
		}
	}
	c.steeredMu.Lock()
	if c.steeredInputs == nil {
		c.steeredInputs = map[string]*codexSteeredInputs{}
	}
	c.steeredInputs[threadID] = &codexSteeredInputs{turnID: turnID, steerIDs: full.SteerIDs, read: true}
	c.steeredMu.Unlock()
	observation.InputTurnIDs = append([]string{turnID}, full.SteerIDs...)
	return nil
}

func (c *Codex) cachedSteeredInputs(threadID, turnID string) ([]string, bool) {
	c.steeredMu.Lock()
	defer c.steeredMu.Unlock()
	cached := c.steeredInputs[threadID]
	if cached == nil || cached.turnID != turnID {
		return nil, false
	}
	cached.read = true
	return cached.steerIDs, true
}

func (c *Codex) forgetUnreadSteeredInputs() {
	c.steeredMu.Lock()
	defer c.steeredMu.Unlock()
	for id, cached := range c.steeredInputs {
		if !cached.read {
			delete(c.steeredInputs, id)
			continue
		}
		cached.read = false
	}
}
