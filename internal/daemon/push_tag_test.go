package daemon

import (
	"sync"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/testkit"
)

func TestAPushIsTitledWithTheAgentsTagAndNeverItsPromptTitle(t *testing.T) {
	for _, test := range []struct {
		kind             surface.SurfaceKind
		alias, name, cwd string
		want             string
	}{
		{surface.KindClaude, "builder", "news-fqs-pilot-b9", "/work/news-fqs-pilot", "@builder"},
		{surface.KindClaude, "", "news-fqs-pilot-b9", "/work/news-fqs-pilot", "news-fqs-pilot-b9"},
		{surface.KindClaude, "", "vps-mangagement-77", "/work/VPS-Mangagement", "vps-mangagement-77"},
		{surface.KindClaude, "", "2026-11-18-mississippi-inactive-voter-sp-8c", "/work/2026-11-18-mississippi-inactive-voter-spike", "2026-11-18-mississippi-inactive-voter-sp-8c"},
		{surface.KindClaude, "", "List files and examine the environment", "/work/env", "Claude agent in env"},
		{surface.KindCodex, "", "acquisition-plans", "/work/deals", "Codex agent in deals"},
		{surface.KindCodex, "", "deals-ab", "/work/deals/", "Codex agent in deals"},
		{surface.KindClaude, "", "agenthail-collab", "/work/agenthail", "Claude agent in agenthail"},
		{surface.KindClaude, "", "news-fqs-pilot-b9", "", "Claude agent"},
		{surface.KindCodex, "", "", "/work/deals", "Codex agent in deals"},
		{surface.KindCodex, "", "Ship it", "/", "Codex agent"},
		{surface.KindNotion, "", "Draft", "", "Notion agent"},
	} {
		if got := sessionTitles(test.kind, test.alias, test.name, test.cwd).push; got != test.want {
			t.Errorf("push title (%s, %q, %q, %q) = %q, want %q", test.kind, test.alias, test.name, test.cwd, got, test.want)
		}
	}
}

func TestADesktopNotificationIsTitledWithTheSessionsAliasElseItsName(t *testing.T) {
	for _, test := range []struct {
		kind             surface.SurfaceKind
		alias, name, cwd string
		want             string
	}{
		{surface.KindClaude, "builder", "news-fqs-pilot-b9", "/work/news-fqs-pilot", "@builder"},
		{surface.KindClaude, "", "news-fqs-pilot-b9", "/work/news-fqs-pilot", "news-fqs-pilot-b9"},
		{surface.KindCodex, "", "Fix the login redirect", "/work/deals", "Fix the login redirect"},
		{surface.KindCodex, "", "  ", "/work/deals", "Codex agent"},
		{surface.KindNotion, "", "", "", "Notion agent"},
	} {
		if got := sessionTitles(test.kind, test.alias, test.name, test.cwd).desktop; got != test.want {
			t.Errorf("desktop title (%s, %q, %q, %q) = %q, want %q", test.kind, test.alias, test.name, test.cwd, got, test.want)
		}
	}
}

func TestAFinishedTurnNamesTheSessionOnTheDesktopButNotInThePush(t *testing.T) {
	d, r, fake, from, _ := daemonFixture(t)
	pushes := newPushRecorder(t, r)
	var mu sync.Mutex
	var desktopTitles []string
	d.notifyDesktop = func(title, _, _, _, _ string, _ []surface.RequestAction) error {
		mu.Lock()
		defer mu.Unlock()
		desktopTitles = append(desktopTitles, title)
		return nil
	}
	from.Name, from.Cwd = "Fix the login redirect for the bank", "/work/deals"
	fake.observations[from.ID] = &surface.TurnObservation{Status: surface.StatusIdle}
	d.observeSession(t.Context(), fake, &from)
	fake.observations[from.ID] = &surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "turn-1"}
	d.observeSession(t.Context(), fake, &from)
	fake.observations[from.ID] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "turn-1", Reply: &surface.ReplyResult{Done: true}}
	d.observeSession(t.Context(), fake, &from)
	testkit.Eventually(t, "a push and a desktop notification", 5*time.Second, func() bool {
		mu.Lock()
		defer mu.Unlock()
		return pushes.count("turn.completed") == 1 && len(desktopTitles) == 1
	})
	if push := pushes.first("turn.completed"); push["title"] != "Codex agent in deals" {
		t.Fatalf("push title %q, want the surface and folder", push["title"])
	}
	mu.Lock()
	defer mu.Unlock()
	if desktopTitles[0] != from.Name {
		t.Fatalf("desktop title %q, want the session's name", desktopTitles[0])
	}
}

func TestARowsTurnCompletionKeepsItsOwnHeadlineAfterALaterTurnEnds(t *testing.T) {
	d, r, fake, from, _ := daemonFixture(t)
	newPushRecorder(t, r)
	runTurn(t, d, fake, &from, "turn-1", "First pass done", "Done.")
	d.background.wait()
	if _, err := r.EndTurn(registry.TurnEnd{SessionID: from.ID, Headline: "Second pass done", Source: registry.TurnSourceTool}, "turn-2", time.Now()); err != nil {
		t.Fatal(err)
	}
	if err := r.BindTurnCompletion(from.ID, "turn-2", time.Now(), 0); err != nil {
		t.Fatal(err)
	}
	row := viewRow(t, d, from.ID)
	if row.TurnCompletion == nil || row.TurnCompletion.TurnID != "turn-1" || row.TurnCompletion.Headline != "First pass done" {
		t.Fatalf("the row's turn completion %+v", row.TurnCompletion)
	}
}
