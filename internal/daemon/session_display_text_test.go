package daemon

import (
	"encoding/json"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/projectresolve"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func TestDisplayCountsUseSingularForOne(t *testing.T) {
	if got := sessionDisplay(dashboardSession{QueueCount: 1}, time.Now()).Detail; got != "1 message waiting" {
		t.Fatalf("detail=%q", got)
	}
	if got := sessionDisplay(dashboardSession{QueueCount: 3}, time.Now()).Detail; got != "3 messages waiting" {
		t.Fatalf("detail=%q", got)
	}
}

func TestALimitStopsNoteIsItsDetailAndAttention(t *testing.T) {
	now := time.Date(2026, 10, 25, 12, 0, 0, 0, time.UTC)
	note := "Its account has room again; restart it to continue"
	row := dashboardSession{Status: surface.StatusIdle, LimitResume: &dashboardLimitResume{State: registry.LimitResumeWaiting, ResetsAt: now.Add(time.Hour), Note: note}}
	display := sessionDisplay(row, now)
	row.Display = &display
	if row.Display.Kind != "limited" || row.Display.Detail != note {
		t.Fatalf("display=%+v", row.Display)
	}
	if attention := rowAttention(row); attention == nil || attention.Reason != note {
		t.Fatalf("attention=%+v", attention)
	}
	row.LimitResume.Note = ""
	if got := sessionDisplay(row, now).Detail; got != "Automatic resume scheduled" {
		t.Fatalf("a stop without a note keeps its generic detail, got %q", got)
	}
}

func TestQuietDetailDoesNotRepeatTheInstantLabel(t *testing.T) {
	now := time.Date(2026, 10, 25, 12, 0, 0, 0, time.UTC)
	row := dashboardSession{Status: surface.StatusBusy, Activity: &surface.Activity{LastProgressAt: now.Add(-11 * time.Minute)}}
	got := sessionDisplay(row, now)
	if got.Detail != "" || got.QuietSince == nil {
		t.Fatalf("display=%+v", got)
	}
}

func TestRevisionRowsFollowStalenessAndGeneration(t *testing.T) {
	record := func() registry.CatalogPresentationRow {
		return registry.CatalogPresentationRow{ID: "s", Freshness: registry.CatalogPresentationFreshness{Generation: 4}}
	}
	a, _ := json.Marshal(newRevisionRow(record(), dashboardSession{}))
	stale := record()
	stale.Freshness.Stale = true
	c, _ := json.Marshal(newRevisionRow(stale, dashboardSession{}))
	if string(a) == string(c) {
		t.Fatal("staleness must change the revision input")
	}
	moved := record()
	moved.Freshness.Generation = 5
	d, _ := json.Marshal(newRevisionRow(moved, dashboardSession{}))
	if string(a) == string(d) {
		t.Fatal("a new projection generation must change the revision input")
	}
}

func TestSearchFindsASessionByItsBranch(t *testing.T) {
	row := dashboardSession{ID: "s1", Name: "task", Cwd: "/w/app", Checkout: &projectresolve.CatalogCheckout{ID: "c1", Path: "/w/app/.worktrees/login", Branch: "Fix-Login"}}
	if !strings.Contains(presentationSearch(row), "fix-login") {
		t.Fatalf("search text %q does not hold the branch", presentationSearch(row))
	}
	row.Checkout = nil
	if strings.Contains(presentationSearch(row), "fix-login") {
		t.Fatal("a session without that checkout matched its branch")
	}
}

func TestSearchFindsASessionByWhyItNeedsThePerson(t *testing.T) {
	now := time.Now()
	row := dashboardSession{ID: "s1", Name: "task", Ask: &dashboardAsk{ID: "ask-1", Title: "Approve the Postgres upgrade", RoutedTo: registry.AskToPerson, AskedAt: now}}
	display := sessionDisplay(row, now)
	row.Display = &display
	row.Attention = rowAttention(row)
	if row.Attention == nil || !strings.Contains(presentationSearch(row), "postgres upgrade") {
		t.Fatalf("attention %+v, search text %q does not hold the ask", row.Attention, presentationSearch(row))
	}
}
