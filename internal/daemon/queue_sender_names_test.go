package daemon

import (
	"slices"
	"testing"

	"github.com/zm2231/agenthail/internal/surface"
)

func TestAQueuedRowNamesItsSenderAsDeliveriesLabelIt(t *testing.T) {
	d, registry, _, _, _ := daemonFixture(t)
	if err := registry.RecordObservedSession(surface.Session{ID: "helper", Name: "Fix the flaky test", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop}); err != nil {
		t.Fatal(err)
	}
	if err := registry.SetAlias("helper-alias", "helper"); err != nil {
		t.Fatal(err)
	}
	fromHelper, _, err := registry.QueueDeliveryWithIntent("to", "Rebase on main.", "", surface.SendOptions{SourceSessionID: "helper"})
	if err != nil {
		t.Fatal(err)
	}
	fromCLI, _, err := registry.QueueDeliveryWithIntent("to", "Nightly tests passed.", "", surface.SendOptions{SourceSessionID: surface.CLISessionID})
	if err != nil {
		t.Fatal(err)
	}
	rows := map[int64]dashboardQueue{}
	for _, item := range getMobileQueue(t, dashboardRouter(d), "").Items {
		rows[item.ID] = item
	}
	if got, want := rows[fromHelper].SenderNames, []string{"@helper-alias", "Fix the flaky test", "helper"}; !slices.Equal(got, want) {
		t.Fatalf("a session's queued row names it %q; want %q", got, want)
	}
	if got := rows[fromCLI].SenderNames; got != nil {
		t.Fatalf("a command line row names a session sender %q", got)
	}
}
