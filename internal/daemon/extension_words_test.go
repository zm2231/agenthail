package daemon

import (
	"encoding/json"
	"net/http"
	"slices"
	"testing"
)

func TestTheExtensionsViewNamesExtensionsMountsStatesAndCapabilitiesInWords(t *testing.T) {
	f := startExtensionFixtureWith(t, map[string]string{
		"extension.json": `{"label": "Fixture", "capabilities": ["read.all", "control.all"], "mounts": [{"name": "console-ui", "label": "Console", "upstream": "http://127.0.0.1:9"}]}`,
	})
	if err := f.d.syncExtensionMounts(); err != nil {
		t.Fatal(err)
	}
	response, body := f.request(t, http.MethodGet, "/api/v1/extensions", "secret", nil)
	var view struct {
		Extensions []struct {
			ID                     string   `json:"id"`
			Name                   string   `json:"name"`
			StateText              string   `json:"stateText"`
			CapabilityWords        []string `json:"capabilityWords"`
			PendingCapabilityWords []string `json:"pendingCapabilityWords"`
			Mounts                 []struct {
				DisplayName string `json:"displayName"`
				StateText   string `json:"stateText"`
			} `json:"mounts"`
		} `json:"extensions"`
	}
	if response.StatusCode != http.StatusOK || json.Unmarshal(body, &view) != nil || len(view.Extensions) != 1 {
		t.Fatalf("GET /api/v1/extensions answered %d %s", response.StatusCode, body)
	}
	ext := view.Extensions[0]
	if ext.Name != "Fixture" || ext.StateText != "Running" || ext.CapabilityWords == nil || len(ext.CapabilityWords) != 0 ||
		!slices.Equal(slices.Sorted(slices.Values(ext.PendingCapabilityWords)), []string{"read every session and its events", "send to any session"}) {
		t.Fatalf("the extension reads %+v", ext)
	}
	if len(ext.Mounts) != 1 || ext.Mounts[0].DisplayName != "Console" || ext.Mounts[0].StateText != "Waits for your OK" {
		t.Fatalf("the mount reads %+v", ext.Mounts)
	}
}

func TestALoadedExtensionWhoseJobFailedHasAProblem(t *testing.T) {
	f := startExtensionFixtureWith(t, map[string]string{
		"server.ts": `export default function (ah: any) { ah.job({ name: 'sync', everySeconds: 3600, run: () => { throw new Error('timed out'); } }); }`,
	})
	if got := extensionNamed(f.d.extensionsView(), "fixture"); got.StateText != "Running" {
		t.Fatalf("before its job failed the extension reads %q", got.StateText)
	}
	f.runJob(t, "sync")
	eventually(t, "the failed job", func() bool {
		return extensionNamed(f.d.extensionsView(), "fixture").StateText == "Has a problem"
	})
}
