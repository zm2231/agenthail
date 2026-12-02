package cli

import (
	"context"
	"errors"
	"fmt"
	"os"
	"strings"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

// sourceSessionID names the calling session: --from, else the conversation id
// the agent's own process puts in every tool command's environment, read at
// call time so a Claude /branch or /resume is attributed to the conversation
// that is running now.
func (a *App) sourceSessionID(ctx context.Context, selector string) (string, error) {
	var envSet []string
	if selector == "" {
		for _, source := range surface.CallerIdentity {
			if id := os.Getenv(source.Variable); id != "" {
				if len(envSet) == 0 {
					selector = id
					if source.Surface != "" {
						selector = source.Surface + ":" + id
					}
				}
				envSet = append(envSet, source.Variable)
			}
		}
	}
	if selector == "" {
		return "", nil
	}
	if err := a.removedIdentity(selector); err != nil {
		return "", err
	}
	if a.registry() != nil {
		registrySelector := selector
		expectedSurface := ""
		if kind, target, qualified := strings.Cut(registrySelector, ":"); qualified {
			expectedSurface = strings.ToLower(kind)
			registrySelector = target
		}
		if id, err := a.registry().ResolveTarget(registrySelector); err == nil {
			kind, _, _, sessionErr := a.registry().GetSession(id)
			if sessionErr == nil && (expectedSurface == "" || expectedSurface == strings.ToLower(kind)) {
				return id, a.removedIdentity(id)
			}
		}
	}
	session, _, err := a.resolveTarget(ctx, selector)
	if err != nil && len(envSet) > 0 {
		registryPath := "unavailable"
		if store := a.registry(); store != nil {
			registryPath = store.Path()
		}
		return "", fmt.Errorf("resolve sender: %s=%s is not a session of the Agenthail whose registry is %s; pass --from with one of its sessions: %w", envSet[0], os.Getenv(envSet[0]), registryPath, err)
	}
	if err != nil {
		return "", fmt.Errorf("resolve sender (use --from surface:session, or leave --from off): %w", err)
	}
	return session.ID, nil
}

// sender is who a command's message or record is from: a session, the
// person, or the Agenthail CLI when an agent the CLI cannot name runs it.
type sender struct {
	session string
	person  bool
}

func (a *App) sender(ctx context.Context, selector string) (sender, error) {
	id, err := a.sourceSessionID(ctx, selector)
	if err != nil || id != "" {
		return sender{session: id}, err
	}
	return sender{person: !surface.InsideAgentSession(os.Getenv)}, nil
}

func (s sender) author() surface.Author {
	if s.person {
		return surface.AuthorPerson
	}
	return ""
}

func (s sender) id() string {
	return surface.SendOptions{SourceSessionID: s.session, Author: s.author()}.Sender()
}

func (s sender) mark(payload map[string]any) {
	if s.session != "" {
		payload["sourceSessionId"] = s.session
	} else if s.person {
		payload["author"] = string(surface.AuthorPerson)
	}
}

func (a *App) callerID(ctx context.Context, selector string) (string, error) {
	caller, err := a.sender(ctx, selector)
	return caller.id(), err
}

// identity rm keeps the identity's session row, so its name and id still resolve.
func (a *App) removedIdentity(id string) error {
	reg := a.registry()
	if reg == nil {
		return nil
	}
	session, err := reg.Session(id)
	if err != nil || !surface.IsAgentIdentity(session) {
		return nil
	}
	if _, err := reg.AgentIdentityOf(id); !errors.Is(err, registry.ErrNoAgentIdentity) {
		return err
	}
	return fmt.Errorf("resolve sender: @%s was removed as an agent identity, so nothing can reply to it; add it again with 'agenthail identity add %s', or send without it", session.Name, session.Name)
}
