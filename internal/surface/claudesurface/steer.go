package claudesurface

import (
	"context"

	"github.com/zm2231/agenthail/internal/surface"
)

// Claude holds an envelope that arrives as a turn, so an agent's words reach
// a session the host does not run only over its socket; the CLI writes a turn
// under its label. Voice relays the person's words from its own session as
// their author.
func ownTurn(ctx context.Context) (person bool, err error) {
	if personTurn(ctx) {
		return true, nil
	}
	switch surface.SourceSessionID(ctx) {
	case "", surface.SystemSessionID, surface.CLISessionID:
		return false, nil
	}
	return false, surface.DeliveryTerminal(surface.ErrNotOwnTurn, surface.DeliveryInvalidRequest)
}

func personTurn(ctx context.Context) bool {
	return surface.ContextAuthor(ctx) == surface.AuthorPerson || surface.SourceSessionID(ctx) == surface.PersonSessionID
}
