package daemon

import (
	"slices"
	"testing"

	"github.com/zm2231/agenthail/internal/surface"
)

func TestAQueuedRowNamesItsSenderOnlyByNamesNoOtherSenderCanCarry(t *testing.T) {
	d, registry, _, _, _ := daemonFixture(t)
	for _, session := range []surface.Session{
		{ID: "lead", Name: "Run the release"},
		{ID: "helper", Name: "Fix the flaky test"},
		{ID: "mimic", Name: "@helper-alias"},
		{ID: "single", Name: "Update the docs"},
		{ID: "quoted", Name: "Write the release \"notes\""},
		{ID: "plain", Name: "Write the release notes"},
		{ID: "twin-a", Name: "Same title"},
		{ID: "twin-b", Name: "Same title"},
		{ID: "lookalike", Name: "Agenthail CLI"},
		{ID: "shadowed", Name: "Same title"},
		{ID: "copy", Name: "shadowed"},
		{ID: "labelled", Name: "agenthail/codex: Bob"},
		{ID: "bob", Name: "Bob"},
	} {
		session.Surface, session.RuntimeKind = surface.KindCodex, surface.RuntimeCodexDesktop
		if err := registry.RecordObservedSession(session); err != nil {
			t.Fatal(err)
		}
	}
	for alias, id := range map[string]string{"releaser": "lead", "helper-alias": "helper"} {
		if err := registry.SetAlias(alias, id); err != nil {
			t.Fatal(err)
		}
	}
	queued := map[string]int64{}
	for _, source := range []string{"lead", "helper", "single", "quoted", "twin-a", "lookalike", "shadowed", "labelled", "bob", surface.CLISessionID} {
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
		"lead":      {"@releaser", "lead"},
		"helper":    {"helper"},
		"single":    {"Update the docs", "single"},
		"quoted":    {"quoted"},
		"twin-a":    {"twin-a"},
		"lookalike": {"lookalike"},
		"shadowed":  {},
		"labelled":  {"agenthail/codex: Bob", "labelled"},
		"bob":       {"Bob", "bob"},
	} {
		if got := rows[queued[source]].SenderNames; got == nil || !slices.Equal(*got, want) {
			t.Fatalf("%s's queued row names it %q; want %q", source, got, want)
		}
	}
	if got := rows[queued[surface.CLISessionID]].SenderNames; got != nil {
		t.Fatalf("a command line row names a session sender %q", *got)
	}
}
