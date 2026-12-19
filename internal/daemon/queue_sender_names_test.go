package daemon

import (
	"encoding/json"
	"net/http"
	"slices"
	"testing"

	"github.com/zm2231/agenthail/internal/surface"
)

func TestAQueuedRowNamesItsSenderOnlyByNamesNoOtherSenderCanCarry(t *testing.T) {
	d, reg, _, _, _ := daemonFixture(t)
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
		if err := reg.RecordObservedSession(session); err != nil {
			t.Fatal(err)
		}
	}
	for alias, id := range map[string]string{"releaser": "lead", "helper-alias": "helper"} {
		if err := reg.SetAlias(alias, id); err != nil {
			t.Fatal(err)
		}
	}
	queued := map[string]int64{}
	for _, source := range []string{"lead", "helper", "single", "quoted", "twin-a", "lookalike", "shadowed", "labelled", "bob", surface.CLISessionID} {
		id, _, err := reg.QueueDeliveryWithIntent("to", "Ready.", "", surface.SendOptions{SourceSessionID: source})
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

func TestAPairedHostsSenderAddressIsNoLocalSessionsName(t *testing.T) {
	laptop, box, _, _ := pairedWithIdentity(t)
	scout := identityID(t, box, "scout")
	if target, err := laptop.reg.ReplyTarget(scout); err != nil || target != "box::@scout" {
		t.Fatalf("the paired host's sender is addressed %q (%v)", target, err)
	}
	if err := laptop.reg.RecordObservedSession(surface.Session{ID: "local", Name: "box::@scout", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop}); err != nil {
		t.Fatal(err)
	}
	identities, err := laptop.reg.SenderIdentities()
	if err != nil {
		t.Fatal(err)
	}
	for _, identity := range identities {
		target, _ := laptop.reg.ReplyTarget(identity.ID)
		address, _ := laptop.reg.Address(identity.ID)
		if identity.Target != target || identity.Address != address {
			t.Fatalf("%s is listed as %q/%q but delivery names it %q/%q", identity.ID, identity.Target, identity.Address, target, address)
		}
	}
	queued, _, err := laptop.reg.QueueDeliveryWithIntent("laptop-a", "Ready.", "", surface.SendOptions{SourceSessionID: "local"})
	if err != nil {
		t.Fatal(err)
	}
	response := laptop.request(t, http.MethodGet, "/api/v1/queue", nil)
	var page mobileQueuePage
	if err := json.Unmarshal(response.Body.Bytes(), &page); err != nil {
		t.Fatal(err)
	}
	found := false
	for _, item := range page.Items {
		if item.ID != queued {
			continue
		}
		found = true
		if item.SenderNames == nil || slices.Contains(*item.SenderNames, "box::@scout") {
			t.Fatalf("a local session titled like a paired host's sender is named %v", item.SenderNames)
		}
	}
	if !found {
		t.Fatalf("queued row %d not listed: %s", queued, response.Body.String())
	}
}
