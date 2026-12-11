package codexsurface

import (
	"context"
	"testing"

	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/surfacetest"
)

func TestAPinnedCodexThreadSendsItsModelUnderTheAccountPrefixAndReportsItBare(t *testing.T) {
	fake, codex, session := settingsThread(t, settingsModels)
	prefix := "acct"
	codex.RouteAccounts(surface.AccountRoutes{Session: func(string, string) string { return prefix }})
	ctx := context.Background()
	if err := codex.SwitchAccount(ctx, session, "", "acct"); err != nil {
		t.Fatal(err)
	}
	if err := codex.SetTurnSetting(ctx, session, "model", "gpt-sol"); err != nil {
		t.Fatal(err)
	}
	settings, err := codex.TurnSettings(ctx, session)
	if err != nil {
		t.Fatal(err)
	}
	if got := surfacetest.SettingValue(t, settings, "model").Value; got != "gpt-sol" {
		t.Fatalf("a pinned thread reports model %q", got)
	}
	prefix = ""
	if err := codex.SwitchAccount(ctx, session, "acct", ""); err != nil {
		t.Fatal(err)
	}
	var sent []any
	for _, call := range fake.Calls("thread/settings/update") {
		sent = append(sent, call["model"])
	}
	if len(sent) != 3 || sent[0] != "acct/gpt-luna" || sent[1] != "acct/gpt-sol" || sent[2] != "gpt-sol" {
		t.Fatalf("models sent=%v", sent)
	}
}
