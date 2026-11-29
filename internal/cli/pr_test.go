package cli

import "testing"

func TestPRLinkSendsTheNamedWorkItem(t *testing.T) {
	app, _, _, api := federatedCLIFixture(t, true)
	api.responses = map[string]string{"pr": `{"ok":true,"result":{"ok":true,"sessionId":"` + vpsBuilder.ID + `","prs":[]}}`}
	if _, err := captureStdout(t, func() error {
		return app.Run([]string{"pr", "link", "42", "--item", "agenthail-W1", "--repo", "acme/app", "--session", "vps::@builder"})
	}); err != nil {
		t.Fatal(err)
	}
	actions, _ := api.recorded()
	if len(actions) != 1 || actions[0]["action"] != "pr" || actions[0]["op"] != "link" || actions[0]["pr"] != "42" || actions[0]["item"] != "agenthail-W1" || actions[0]["repo"] != "acme/app" {
		t.Fatalf("actions=%v", actions)
	}
}
