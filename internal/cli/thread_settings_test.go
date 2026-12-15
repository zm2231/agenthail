package cli

import (
	"fmt"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/zm2231/agenthail/internal/surface"
)

func TestThreadSettingsShowsWhereEachSettingCameFromAndWhatIsUnknown(t *testing.T) {
	app, store := cliFixture(t, &cliSurface{kind: surface.KindClaude})
	if err := store.RecordObservedSession(surface.Session{ID: "s1", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Cwd: t.TempDir(), Status: surface.StatusIdle}); err != nil {
		t.Fatal(err)
	}
	if err := store.SetAlias("builder", "s1"); err != nil {
		t.Fatal(err)
	}
	body := `{"sessionId":"s1","surface":"claude","configRoot":{"name":"work","root":"/home/me/.work/.claude","source":"config","missing":true},"model":{"value":"claude-private","source":"transcript","listed":false},"effort":null,"permission":{"mode":"acceptEdits","source":"transcript"},"ceiling":{"permission":"edits"},"account":{"provider":"claude","proxy":"shared","current":{"account":"claude-team.json","label":"team@example.com","prefix":"team","source":"project"},"options":[{"account":"claude-dev.json","label":"dev@example.com","room":false},{"account":"claude-team.json","label":"team@example.com","room":true}]},"unavailable":{"effort":"only a session the Claude host runs reports its effort"}}`
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path != "/api/v1/session-settings" || r.URL.Query().Get("id") != "s1" {
			http.NotFound(w, r)
			return
		}
		fmt.Fprint(w, body)
	}))
	t.Cleanup(server.Close)
	app.catalogDaemonRunning = func() bool { return true }
	app.daemonAPIOverride = func() (*daemonAPIClient, error) {
		return &daemonAPIClient{baseURL: server.URL, httpClient: server.Client()}, nil
	}

	out, err := captureStdout(t, func() error { return app.Run([]string{"thread", "settings", "@builder"}) })
	if err != nil {
		t.Fatal(err)
	}
	for _, want := range []string{
		"model        claude-private [custom]  (transcript)",
		"permission   acceptEdits  (transcript)",
		"config root  work  /home/me/.work/.claude  [does not exist]  (from claudeConfigDirs)",
		"ceiling      edits",
		"account      team@example.com (project) on proxy shared",
		"claude-dev.json  dev@example.com  [no room]",
		"effort       unknown: only a session the Claude host runs reports its effort",
	} {
		if !strings.Contains(out, want) {
			t.Fatalf("output lacks %q:\n%s", want, out)
		}
	}
	out, err = captureStdout(t, func() error { return app.Run([]string{"thread", "settings", "s1", "--json"}) })
	if err != nil || !strings.Contains(out, `"unavailable":{"effort"`) {
		t.Fatalf("json=%s err=%v", out, err)
	}
	body = `{"sessionId":"s1","surface":"claude","account":{"provider":"claude","proxy":"shared","current":{},"options":[],"optionsProblem":{"problem":"key_missing","message":"No management key for the shared proxy on this host; its accounts are not readable here.","fix":"Add one with agenthail proxies key shared --key-file <path>."}}}`
	out, err = captureStdout(t, func() error { return app.Run([]string{"thread", "settings", "@builder"}) })
	if err != nil || !strings.Contains(out, "no accounts to pick: No management key for the shared proxy") || !strings.Contains(out, "agenthail proxies key shared") {
		t.Fatalf("output=%s err=%v", out, err)
	}
	body = `{"sessionId":"s1","surface":"claude","launch":{"proxy":"shared","at":"2026-12-15T10:00:00Z"},"account":{"provider":"claude","proxy":"shared","pool":true,"current":{"source":"session"},"options":[]}}`
	out, err = captureStdout(t, func() error { return app.Run([]string{"thread", "settings", "@builder"}) })
	if err != nil || !strings.Contains(out, "account      via pool shared, account Automatic (this session)") || strings.Contains(out, "pool  ") {
		t.Fatalf("a pooled session reads:\n%s err=%v", out, err)
	}
	body = `{"sessionId":"s1","surface":"claude","launch":{"why":"the Claude pool is off","at":"2026-12-15T10:00:00Z"},"account":null,"unavailable":{"account":"it last started on its own sign-in, not the Claude pool: the Claude pool is off"}}`
	out, err = captureStdout(t, func() error { return app.Run([]string{"thread", "settings", "@builder"}) })
	if err != nil || !strings.Contains(out, "pool         not used: the Claude pool is off") {
		t.Fatalf("a session off the pool reads:\n%s err=%v", out, err)
	}
}
