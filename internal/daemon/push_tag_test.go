package daemon

import (
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/notify"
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
	d.notifyDesktop = func(title, _, _, _, _ string, _ notify.Buttons) error {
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

func TestNoticesNamingAnUnaliasedSessionKeepItsTitleOutOfThePush(t *testing.T) {
	d, r, _, from, to := daemonFixture(t)
	pushes := newPushRecorder(t, r)
	var mu sync.Mutex
	var desktop []string
	d.notifyDesktop = func(_, message, _, _, _ string, _ notify.Buttons) error {
		mu.Lock()
		defer mu.Unlock()
		desktop = append(desktop, message)
		return nil
	}
	const prompt = "Wire my bank login"
	from.Name, from.Cwd = prompt, "/work/deals"
	to.Name, to.Cwd = "Read my tax return", "/work/taxes"
	for _, session := range []surface.Session{from, to} {
		if err := r.RecordObservedSession(session); err != nil {
			t.Fatal(err)
		}
	}
	d.notifyAgentAction(t.Context(), from.ID, "archived a session")
	if err := d.noticeStoppedGoal(t.Context(), from, &surface.GoalState{Objective: "ship it", Status: surface.GoalStatusBlocked, Reason: "needs a token", CreatedAt: time.Now().Add(-time.Hour)}); err != nil {
		t.Fatal(err)
	}
	d.notifyReplacement(t.Context(), registry.CoordinatorHistoryEntry{ID: 1, Name: "lead", SessionID: from.ID, PreviousSessionID: "old-lead", ChangedBy: to.ID, Reason: "gone: x"})
	events := []string{"agent.acted", "session.goal.stopped", "coordinator.replaced"}
	testkit.Eventually(t, "a push for each notice", 5*time.Second, func() bool {
		for _, event := range events {
			if pushes.count(event) != 1 {
				return false
			}
		}
		return true
	})
	for _, event := range events {
		push := pushes.first(event)
		if text := push["title"] + " " + push["message"]; strings.Contains(text, prompt) || strings.Contains(text, to.Name) || !strings.Contains(text, "Codex agent in deals") {
			t.Errorf("%s push %q names a session by its title, or not by its surface and folder", event, text)
		}
	}
	mu.Lock()
	defer mu.Unlock()
	if len(desktop) != len(events) {
		t.Fatalf("desktop notices %q", desktop)
	}
	for _, message := range desktop {
		if !strings.Contains(message, prompt) {
			t.Errorf("desktop notice %q does not name the session by its title", message)
		}
	}
	if !strings.Contains(desktop[2], to.Name) {
		t.Errorf("desktop notice %q does not name who replaced the lead", desktop[2])
	}
}
