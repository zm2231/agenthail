package daemon

import (
	"slices"
	"testing"

	"github.com/zm2231/agenthail/internal/surface"
)

func TestAQueuedRowNamesItsSenderAsDeliveriesLabelIt(t *testing.T) {
	d, registry, _, _, _ := daemonFixture(t)
	for _, session := range []surface.Session{
		{ID: "helper", Name: "Fix the flaky test"},
		{ID: "solo", Name: "Write the release \"notes\""},
		{ID: "twin-a", Name: "Same title"},
		{ID: "twin-b", Name: "Same title"},
		{ID: "mimic", Name: "@helper-alias"},
	} {
		session.Surface, session.RuntimeKind = surface.KindCodex, surface.RuntimeCodexDesktop
		if err := registry.RecordObservedSession(session); err != nil {
			t.Fatal(err)
		}
	}
	if err := registry.SetAlias("helper-alias", "helper"); err != nil {
		t.Fatal(err)
	}
	queued := map[string]int64{}
	for _, source := range []string{"helper", "solo", "twin-a", "mimic", surface.CLISessionID} {
		id, _, err := registry.QueueDeliveryWithIntent("to", "Ready.", "", surface.SendOptions{SourceSessionID: source})
		if err != nil {
			t.Fatal(err)
		}
		queued[source] = id
	}
	rows := map[int64]dashboardQueue{}
	for _, item := range getMobileQueue(t, dashboardRouter(d), "").Items {
		rows[item.ID] = item
	}
	for source, want := range map[string][]string{
		"helper": {"@helper-alias", "helper"},
		"solo":   {"Write the release notes", "solo"},
		"twin-a": {"twin-a"},
		"mimic":  {"mimic"},
	} {
		if got := rows[queued[source]].SenderNames; !slices.Equal(got, want) {
			t.Fatalf("%s's queued row names it %q; want %q", source, got, want)
		}
	}
	if got := rows[queued[surface.CLISessionID]].SenderNames; got != nil {
		t.Fatalf("a command line row names a session sender %q", got)
	}
}
