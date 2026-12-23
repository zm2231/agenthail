package cli

import (
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"testing"

	"github.com/zm2231/agenthail/internal/surface"
)

func typeOnStdin(t *testing.T, text string) {
	t.Helper()
	path := filepath.Join(t.TempDir(), "stdin")
	if err := os.WriteFile(path, []byte(text), 0600); err != nil {
		t.Fatal(err)
	}
	file, err := os.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	previous := os.Stdin
	os.Stdin = file
	t.Cleanup(func() { os.Stdin = previous; file.Close() })
}

func TestASecretAnswerIsReadFromStdinAndRefusedAsAnArgument(t *testing.T) {
	const secret = "NOT-A-REAL-TOKEN-zq81"
	const single = `{"question":"What is the token?","header":"","secret":true,"options":[{"label":"None","description":""}]}`
	const mixed = single + `,{"question":"Which region?","header":"","secret":false}`
	for name, test := range map[string]struct {
		questions, stdin string
		args             []string
		want             map[string]any
		refused          string
	}{
		"stdin":              {single, secret + "\n", nil, map[string]any{"answers": map[string]any{"What is the token?": secret}}, ""},
		"option number":      {single, "", []string{"1"}, map[string]any{"choices": []any{"o0"}}, ""},
		"deny":               {single, "", []string{"deny"}, map[string]any{"choices": []any{"deny"}}, ""},
		"mixed":              {mixed, secret, []string{"--answers", `{"Which region?":"East"}`}, map[string]any{"answers": map[string]any{"What is the token?": secret, "Which region?": "East"}}, ""},
		"argument":           {single, "", []string{secret}, nil, "leave it out of the command"},
		"answers argument":   {mixed, "", []string{"--answers", `{"What is the token?":"` + secret + `"}`}, nil, "leave it out of the command"},
		"nothing on stdin":   {single, "", nil, nil, "no answer to"},
		"ordinary, no reply": {`{"question":"Which region?","header":"","secret":false}`, "East\n", nil, nil, "usage:"},
	} {
		t.Run(name, func(t *testing.T) {
			fake := &cliSurface{kind: surface.KindCodex, sessions: map[string]surface.Session{}, caps: surface.Capabilities{Send: true, Reply: true}}
			app, reg := cliFixture(t, fake)
			session := surface.Session{ID: "thread-1", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexAppServer, Name: "deploy"}
			fake.sessions[session.ID] = session
			if err := reg.RecordObservedSession(session); err != nil {
				t.Fatal(err)
			}
			var sent map[string]any
			server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				if r.URL.Path == "/api/v1/requests" {
					_, _ = io.WriteString(w, `{"requests":[{"id":"ask-1","kind":"question","tool":"request_user_input","createdAt":"2026-10-20T10:00:00Z","questions":[`+test.questions+`]}]}`)
					return
				}
				var action map[string]any
				_ = json.NewDecoder(r.Body).Decode(&action)
				sent, _ = action["decision"].(map[string]any)
				_, _ = io.WriteString(w, `{"ok":true,"result":{"requestId":"ask-1","outcome":"answered"}}`)
			}))
			t.Cleanup(server.Close)
			app.catalogDaemonRunning = func() bool { return true }
			app.daemonAPIOverride = func() (*daemonAPIClient, error) {
				return &daemonAPIClient{baseURL: server.URL, token: "dashboard-synthetic", httpClient: server.Client()}, nil
			}
			typeOnStdin(t, test.stdin)
			output, err := captureStdout(t, func() error { return app.Run(append([]string{"answer", "thread-1"}, test.args...)) })
			if test.refused != "" {
				if err == nil || !strings.Contains(err.Error(), test.refused) || strings.Contains(err.Error(), secret) || sent != nil {
					t.Fatalf("err=%v sent=%v, want %q with nothing sent", err, sent != nil, test.refused)
				}
				return
			}
			if err != nil || strings.Contains(output, secret) {
				t.Fatalf("output=%q err=%v", output, err)
			}
			if !reflect.DeepEqual(sent, test.want) {
				t.Fatalf("sent %v, want %v", sent, test.want)
			}
		})
	}
}
