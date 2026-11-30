package cli

import (
	"context"
	"errors"
	"strings"
	"testing"

	"github.com/zm2231/agenthail/internal/surface"
)

type qualifiedOnlySurface struct {
	*cliSurface
	resolved []string
}

func (s *qualifiedOnlySurface) QualifiedOnly() {}

func (s *qualifiedOnlySurface) Resolve(ctx context.Context, target string) (*surface.Session, error) {
	s.resolved = append(s.resolved, target)
	return s.cliSurface.Resolve(ctx, target)
}

func TestUnknownNameNeverSearchesAQualifiedOnlySurface(t *testing.T) {
	claude := &cliSurface{kind: surface.KindClaude, sessions: map[string]surface.Session{}}
	app, _ := cliFixture(t, claude)
	notion := &qualifiedOnlySurface{cliSurface: &cliSurface{
		kind:     surface.KindNotion,
		sessions: map[string]surface.Session{"launch-notes": {ID: "thread-1", Surface: surface.KindNotion, RuntimeKind: surface.RuntimeNotionWeb, Name: "launch-notes"}},
	}}
	app.Surfaces = append(app.Surfaces, SurfaceEntry{Name: string(surface.KindNotion), Surface: notion})
	for _, args := range [][]string{
		{"pr", "link", "999999", "--session", "nosuch-session-xyz"},
		{"send", "nosuch-session-xyz", "hello"},
		{"last", "nosuch-session-xyz"},
		{"thread", "status", "nosuch-session-xyz"},
		{"steer", "nosuch-session-xyz", "hello"},
		{"send", "launch-notes", "hello"},
	} {
		_, err := captureStdout(t, func() error { return app.Run(args) })
		if err == nil || !strings.Contains(err.Error(), "no session matched") || strings.Contains(err.Error(), "bridge") {
			t.Fatalf("%v: err=%v", args, err)
		}
	}
	if len(notion.resolved) != 0 {
		t.Fatalf("an unqualified target searched the qualified-only surface: %v", notion.resolved)
	}
	session, adapter, err := app.resolveTarget(context.Background(), "notion:launch-notes")
	if err != nil || adapter.Name() != surface.KindNotion || session.ID != "thread-1" {
		t.Fatalf("session=%+v err=%v", session, err)
	}
}

func TestUnsearchableLocalSurfaceNeverHandsAnUnqualifiedNameToAPairedHost(t *testing.T) {
	app, _, fake, _ := federatedCLIFixture(t, true)
	if _, _, remote, err := app.resolveAnyTarget(context.Background(), "builder"); err != nil || remote == nil || remote.ID != vpsBuilder.ID {
		t.Fatalf("with every local surface searched: remote=%+v err=%v", remote, err)
	}
	fake.resolveErr = surface.DeliveryUnavailable(errors.New("connect Codex Desktop renderer bridge: connection refused"))
	_, _, remote, err := app.resolveAnyTarget(context.Background(), "builder")
	if remote != nil || err == nil || err.Error() != "no session matched 'builder' here; codex could not be searched" {
		t.Fatalf("remote=%+v err=%v", remote, err)
	}
}
