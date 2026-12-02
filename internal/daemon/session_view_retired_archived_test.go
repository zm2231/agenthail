package daemon

import (
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func TestARetiredArchivedSessionCountsUnderTheStatusItShows(t *testing.T) {
	retired := []registry.CatalogRetiredCount{
		{Surface: "claude", Status: surface.StatusOffline, Archived: true, Sessions: 2},
		{Surface: "claude", Status: surface.StatusOffline, Sessions: 3},
	}
	count := func(status string) SessionViewCount {
		plan := sessionViewPlan{view: SessionView{Counts: map[string]SessionViewCount{}}}
		plan.countRetired(retired, SessionViewFilters{Status: status}, time.Now())
		return plan.view.Counts["archived"]
	}
	if got := count("idle"); got.Sessions != 2 {
		t.Fatalf("archived sessions shown as Archived count as idle, got %+v", got)
	}
	if got := count("offline"); got.Sessions != 0 {
		t.Fatalf("archived sessions no longer count under the status they had, got %+v", got)
	}
}

func TestAnArchivedSessionLeftBusyOrAskingCountsAsNeitherWorkingNorNeedingYou(t *testing.T) {
	left := dashboardSession{Status: surface.StatusBusy, Archived: true, Attention: &daemonapi.SessionAttention{Kind: "request"}}
	if presentationWorking(&left) || presentationNeedsYou(&left) {
		t.Fatal("an archived session counts in Working or Needs you")
	}
	left.Archived = false
	if !presentationWorking(&left) || !presentationNeedsYou(&left) {
		t.Fatal("the same session unarchived should count")
	}
}
