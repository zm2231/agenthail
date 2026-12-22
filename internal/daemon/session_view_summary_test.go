package daemon

import (
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/surface"
)

func TestAFamilyWaitingOnThePersonCountsOnlyAsNeedingThem(t *testing.T) {
	now := time.Now()
	rows := []dashboardSession{
		{ID: "busy", Status: surface.StatusBusy},
		{ID: "asking", Status: surface.StatusBusy, Attention: &daemonapi.SessionAttention{Kind: "ask"}},
		{ID: "worker", Status: surface.StatusBusy, Subagent: &surface.Subagent{ParentID: "asking", RootID: "asking"}},
		{ID: "archived", Status: surface.StatusBusy, Archived: true, QueueCount: 5},
		{ID: "idle", Status: surface.StatusIdle, QueueCount: 2, Subagent: &surface.Subagent{ParentID: "archived", RootID: "archived"}},
	}
	summary := newSessionViewPlan(rows, "all", SessionViewFilters{}, now).view.Summary
	if summary.WorkingFamilies != 1 || summary.AttentionFamilies != 1 || summary.QueuedMessages != 2 {
		t.Fatalf("summary=%+v, want 1 working, 1 needing the person (not also working) and 2 queued", summary)
	}
}
