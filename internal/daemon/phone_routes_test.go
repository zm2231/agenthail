package daemon

import (
	"bufio"
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"sort"
	"strings"
	"testing"
	"time"
)

// iosAPIRoutes finds the routes the iPhone app can call by reading its
// sources: the files native/project.yml compiles into the AgenthailIOS target,
// every function there whose body names an /api/v1 path, and of those the
// ones some file in the target calls. A path built by interpolation is cut at
// the interpolation, so "/api/v1/projects/\(id)/brief" reads as
// "/api/v1/projects/". It over-counts (a Mac-only method in a shared file is
// included when any iOS file calls a function of the same name), which only
// adds routes to check.
func iosAPIRoutes(t *testing.T) map[string][]string {
	t.Helper()
	native := filepath.Join("..", "..", "native")
	files := iosTargetSources(t, native)
	definition := regexp.MustCompile(`func\s+(\w+)\s*(?:<[^>]*>)?\(`)
	literal := regexp.MustCompile(`"(/api/v1/[^"?\\]*)`)
	sources := map[string]string{}
	routes := map[string][]string{}
	for _, file := range files {
		data, err := os.ReadFile(file)
		if err != nil {
			t.Fatal(err)
		}
		text := string(data)
		sources[file] = text
		found := definition.FindAllStringSubmatchIndex(text, -1)
		for i, match := range found {
			end := len(text)
			if i+1 < len(found) {
				end = found[i+1][0]
			}
			name := text[match[2]:match[3]]
			for _, path := range literal.FindAllStringSubmatch(text[match[1]:end], -1) {
				if !slices.Contains(routes[name], path[1]) {
					routes[name] = append(routes[name], path[1])
				}
			}
		}
	}
	called := map[string][]string{}
	for name, paths := range routes {
		call := regexp.MustCompile(`[.\s(]` + name + `\(`)
		for _, text := range sources {
			uses := len(call.FindAllStringIndex(text, -1)) - len(regexp.MustCompile(`func\s+`+name+`\s*(?:<[^>]*>)?\(`).FindAllStringIndex(text, -1))
			if uses > 0 {
				called[name] = paths
				break
			}
		}
	}
	return called
}

func iosTargetSources(t *testing.T, native string) []string {
	t.Helper()
	file, err := os.Open(filepath.Join(native, "project.yml"))
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	var paths []string
	inTarget := false
	scanner := bufio.NewScanner(file)
	for scanner.Scan() {
		line := scanner.Text()
		if strings.HasPrefix(line, "  ") && !strings.HasPrefix(line, "   ") {
			inTarget = strings.TrimSpace(line) == "AgenthailIOS:"
			continue
		}
		if path, ok := strings.CutPrefix(strings.TrimSpace(line), "- path: "); ok && inTarget {
			paths = append(paths, strings.TrimSpace(path))
		}
	}
	if err := scanner.Err(); err != nil {
		t.Fatal(err)
	}
	var files []string
	for _, path := range paths {
		full := filepath.Join(native, path)
		info, err := os.Stat(full)
		if err != nil {
			t.Fatalf("project.yml lists %s for the iOS target: %v", path, err)
		}
		if !info.IsDir() {
			files = append(files, full)
			continue
		}
		err = filepath.WalkDir(full, func(path string, entry os.DirEntry, err error) error {
			if err == nil && !entry.IsDir() && strings.HasSuffix(path, ".swift") {
				files = append(files, path)
			}
			return err
		})
		if err != nil {
			t.Fatal(err)
		}
	}
	if len(files) < 50 {
		t.Fatalf("read only %d iOS sources from project.yml; the target's layout changed", len(files))
	}
	return files
}

type phoneProbe struct {
	method   string
	path     string
	body     string
	settings string
}

// A probe with settings set is a phone request that needs the settings scope
// on purpose; settings holds the reason.
var phoneProbes = map[string][]phoneProbe{
	"/api/v1/actions":                           {{method: http.MethodPost, path: "/api/v1/actions", body: `{"action":"status"}`}},
	"/api/v1/agents":                            {{method: http.MethodGet, path: "/api/v1/agents"}, {method: http.MethodPost, path: "/api/v1/agents", body: `{}`, settings: "a role decides which person-only actions an agent may take, so changing one would grant settings through an agent"}},
	"/api/v1/catalog-events":                    {{method: http.MethodGet, path: "/api/v1/catalog-events"}},
	"/api/v1/decisions":                         {{method: http.MethodGet, path: "/api/v1/decisions"}},
	"/api/v1/device":                            {{method: http.MethodDelete, path: "/api/v1/device"}},
	"/api/v1/device/connection-drops":           {{method: http.MethodPost, path: "/api/v1/device/connection-drops", body: `{}`}},
	"/api/v1/device/push":                       {{method: http.MethodPut, path: "/api/v1/device/push", body: `{}`}, {method: http.MethodDelete, path: "/api/v1/device/push"}},
	"/api/v1/events":                            {{method: http.MethodGet, path: "/api/v1/events"}},
	"/api/v1/extensions":                        {{method: http.MethodGet, path: "/api/v1/extensions"}},
	"/api/v1/extensions/build":                  {{method: http.MethodPost, path: "/api/v1/extensions/build", body: `{}`}},
	"/api/v1/extensions/history":                {{method: http.MethodGet, path: "/api/v1/extensions/history?limit=50"}},
	"/api/v1/extensions/history/":               {{method: http.MethodPost, path: "/api/v1/extensions/history/r1/undo"}},
	"/api/v1/inbox":                             {{method: http.MethodGet, path: "/api/v1/inbox"}},
	"/api/v1/ledger":                            {{method: http.MethodGet, path: "/api/v1/ledger"}},
	"/api/v1/models":                            {{method: http.MethodGet, path: "/api/v1/models?surface=claude"}},
	"/api/v1/notification-preferences":          {{method: http.MethodGet, path: "/api/v1/notification-preferences"}, {method: http.MethodPost, path: "/api/v1/notification-preferences", body: `{}`}},
	"/api/v1/pairings":                          {{method: http.MethodGet, path: "/api/v1/pairings?id=p1", settings: "only the Mac and the dashboard show pairing codes; the iOS model's own cancelPairing matches the name of the Mac's call"}},
	"/api/v1/pair":                              {{method: http.MethodPost, path: "/api/v1/pair", body: `{}`}},
	"/api/v1/projects/":                         {{method: http.MethodPost, path: "/api/v1/projects/p1/brief", body: `{}`}},
	"/api/v1/projects/project-fieldnotes/brief": {{method: http.MethodPost, path: "/api/v1/projects/project-fieldnotes/brief", body: `{}`}},
	"/api/v1/projects/activity":                 {{method: http.MethodGet, path: "/api/v1/projects/activity"}},
	"/api/v1/projects/tiles":                    {{method: http.MethodPut, path: "/api/v1/projects/tiles", body: `{}`}},
	"/api/v1/prompts":                           {{method: http.MethodGet, path: "/api/v1/prompts"}},
	"/api/v1/proxies/prefer":                    {{method: http.MethodGet, path: "/api/v1/proxies/prefer?proxy=p1&account=a1"}, {method: http.MethodPost, path: "/api/v1/proxies/prefer", body: `{"proxy":"p1","account":"a1"}`}},
	"/api/v1/queue":                             {{method: http.MethodGet, path: "/api/v1/queue"}},
	"/api/v1/requests":                          {{method: http.MethodGet, path: "/api/v1/requests"}},
	"/api/v1/search":                            {{method: http.MethodGet, path: "/api/v1/search?q=x"}},
	"/api/v1/session":                           {{method: http.MethodGet, path: "/api/v1/session?id=missing"}},
	"/api/v1/session-attachment":                {{method: http.MethodGet, path: "/api/v1/session-attachment?id=missing"}},
	"/api/v1/session-view":                      {{method: http.MethodGet, path: "/api/v1/session-view?sessionId=missing&name=x"}},
	"/api/v1/session-view/call":                 {{method: http.MethodPost, path: "/api/v1/session-view/call?sessionId=missing&name=x", body: `{}`}},
	"/api/v1/session-commands":                  {{method: http.MethodGet, path: "/api/v1/session-commands?id=missing"}},
	"/api/v1/session-files":                     {{method: http.MethodGet, path: "/api/v1/session-files?id=missing"}},
	"/api/v1/session-metadata":                  {{method: http.MethodGet, path: "/api/v1/session-metadata?id=missing"}},
	"/api/v1/session-moves":                     {{method: http.MethodPost, path: "/api/v1/session-moves", body: `{}`}},
	"/api/v1/session-options":                   {{method: http.MethodGet, path: "/api/v1/session-options?surface=claude"}},
	"/api/v1/session-settings":                  {{method: http.MethodGet, path: "/api/v1/session-settings?id=x"}},
	"/api/v1/session-options/claude-pick":       {{method: http.MethodGet, path: "/api/v1/session-options/claude-pick"}},
	"/api/v1/session-options/claude-usage":      {{method: http.MethodGet, path: "/api/v1/session-options/claude-usage?root=x"}},
	"/api/v1/session-stream":                    {{method: http.MethodGet, path: "/api/v1/session-stream?id=missing"}},
	"/api/v1/session-stream-body":               {{method: http.MethodGet, path: "/api/v1/session-stream-body?id=missing"}},
	"/api/v1/settings":                          {{method: http.MethodPost, path: "/api/v1/settings", body: `{"action":"claude-default-root","claudeDefaultRoot":""}`}},
	"/api/v1/snapshot":                          {{method: http.MethodGet, path: "/api/v1/snapshot"}},
	"/api/v1/ui":                                {{method: http.MethodGet, path: "/api/v1/ui?class=phone&device=Phone"}, {method: http.MethodPost, path: "/api/v1/ui?class=phone&device=Phone", body: `{"action":"set","set":["text.scale@device:Phone = 1.2"]}`}},
	"/api/v1/ui/background":                     {{method: http.MethodGet, path: "/api/v1/ui/background?class=phone"}},
	"/api/v1/uploads":                           {{method: http.MethodPost, path: "/api/v1/uploads", body: `{}`}},
	"/api/v1/usage":                             {{method: http.MethodGet, path: "/api/v1/usage"}},
	"/api/v1/version":                           {{method: http.MethodGet, path: "/api/v1/version"}},
	"/api/v1/voice/peer":                        {{method: http.MethodGet, path: "/api/v1/voice/peer"}},
	"/api/v1/web-session":                       {{method: http.MethodPost, path: "/api/v1/web-session"}},
}

func TestEveryPhoneRouteTakesAPhoneToken(t *testing.T) {
	d, _, _, _, _ := daemonFixture(t)
	handler := d.dashboardHandler(&dashboardServer{token: dashboardTestToken})
	called := iosAPIRoutes(t)
	var paths []string
	for name, literals := range called {
		for _, path := range literals {
			if _, ok := phoneProbes[path]; !ok {
				t.Errorf("the iPhone app calls %s (from %s) and phoneProbes has no request for it; add the request the app makes", path, name)
			}
			if !slices.Contains(paths, path) {
				paths = append(paths, path)
			}
		}
	}
	sort.Strings(paths)
	for _, path := range paths {
		for _, probe := range phoneProbes[path] {
			_, token, err := d.Registry.CompleteDevicePairing(mustCreatePairing(t, d), "Phone", "")
			if err != nil {
				t.Fatal(err)
			}
			ctx, cancel := context.WithTimeout(context.Background(), 200*time.Millisecond)
			request := httptest.NewRequest(probe.method, probe.path, strings.NewReader(probe.body)).WithContext(ctx)
			request.Header.Set("Authorization", "Bearer "+token)
			request.Header.Set("Content-Type", "application/json")
			response := httptest.NewRecorder()
			handler.ServeHTTP(response, request)
			cancel()
			var failure struct {
				Error struct {
					Code    string `json:"code"`
					Message string `json:"message"`
				} `json:"error"`
			}
			_ = json.Unmarshal(response.Body.Bytes(), &failure)
			if unrouted(response) {
				t.Errorf("%s %s reached no route: %s", probe.method, probe.path, response.Body.String())
				continue
			}
			refused := response.Code == http.StatusUnauthorized && failure.Error.Code == "unauthorized" || failure.Error.Code == "missing_scope"
			switch {
			case probe.settings != "" && failure.Error.Code != "missing_scope":
				t.Errorf("%s %s is listed as needing settings (%s) but a phone token got status=%d %+v", probe.method, probe.path, probe.settings, response.Code, failure.Error)
			case probe.settings == "" && refused:
				t.Errorf("%s %s refused a phone token: status=%d %+v", probe.method, probe.path, response.Code, failure.Error)
			}
		}
	}
}

func unrouted(response *httptest.ResponseRecorder) bool {
	if response.Code != http.StatusNotFound && response.Code != http.StatusMethodNotAllowed {
		return false
	}
	var failure struct {
		Error struct {
			Code string `json:"code"`
		} `json:"error"`
	}
	if json.Unmarshal(response.Body.Bytes(), &failure) != nil {
		return true
	}
	return failure.Error.Code == "unknown_route"
}

func TestAPhoneProbeOnAnUnknownPathIsCaught(t *testing.T) {
	d, _, _, _, _ := daemonFixture(t)
	handler := d.dashboardHandler(&dashboardServer{token: dashboardTestToken})
	for _, probe := range []struct{ method, path string }{
		{http.MethodGet, "/api/v1/no-such-route"},
		{http.MethodGet, "/api/v1/extensions/build"},
	} {
		response := httptest.NewRecorder()
		request := httptest.NewRequest(probe.method, probe.path, nil)
		request.Header.Set("Authorization", "Bearer "+dashboardTestToken)
		handler.ServeHTTP(response, request)
		if !unrouted(response) {
			t.Errorf("%s %s was not told apart from a handler's answer: status=%d body=%s", probe.method, probe.path, response.Code, response.Body.String())
		}
	}
}

func TestAPhoneTokenMissingAScopeIsForbiddenNotUnauthorized(t *testing.T) {
	d, _, _, _, _ := daemonFixture(t)
	handler := d.dashboardHandler(&dashboardServer{token: dashboardTestToken})
	device, token, err := d.Registry.CompleteDevicePairing(mustCreatePairing(t, d), "Phone", "")
	if err != nil {
		t.Fatal(err)
	}
	call := func(token, method, path, body string) (int, string, string) {
		request := httptest.NewRequest(method, path, strings.NewReader(body))
		request.Header.Set("Authorization", "Bearer "+token)
		request.Header.Set("Content-Type", "application/json")
		response := httptest.NewRecorder()
		handler.ServeHTTP(response, request)
		var failure struct {
			Error struct {
				Code    string `json:"code"`
				Message string `json:"message"`
			} `json:"error"`
		}
		_ = json.Unmarshal(response.Body.Bytes(), &failure)
		return response.Code, failure.Error.Code, failure.Error.Message
	}
	for _, refused := range []struct{ method, path, body string }{
		{http.MethodGet, "/api/v1/devices", ""},
		{http.MethodPost, "/api/v1/settings", `{"action":"person-name","personName":"Mallory"}`},
		{http.MethodPost, "/api/v1/ui?class=phone&device=Phone", `{"action":"set","set":["theme = dark"]}`},
		{http.MethodPost, "/api/v1/ui?class=phone&device=Phone", `{"action":"set","set":["text.scale@device:Phone = 1.2","glass.blur = 4"]}`},
		{http.MethodPost, "/api/v1/ui?class=phone&device=Phone", `{"action":"set","set":["text.scale = 1.2"]}`},
		{http.MethodPost, "/api/v1/ui?class=phone&device=Studio", `{"action":"set","set":["text.scale@device:Studio = 1.2"]}`},
		{http.MethodPost, "/api/v1/agents", `{}`},
	} {
		status, code, message := call(token, refused.method, refused.path, refused.body)
		if status != http.StatusForbidden || code != "missing_scope" || message != "This device's token does not hold the settings scope." {
			t.Errorf("%s %s %s: status=%d code=%q message=%q", refused.method, refused.path, refused.body, status, code, message)
		}
	}
	store, err := d.ui.open()
	if err != nil {
		t.Fatal(err)
	}
	if state, err := store.Current(); err != nil || strings.Contains(state.Text, "Studio") || strings.Contains(state.Text, "theme") {
		t.Fatalf("a refused ui change was written: %q %v", state.Text, err)
	}
	if name, err := d.Registry.PersonNameSetting(); err != nil || name != "" {
		t.Fatalf("a refused person-name change was applied: %q %v", name, err)
	}
	if status, code, _ := call("ahd_never_issued", http.MethodGet, "/api/v1/devices", ""); status != http.StatusUnauthorized || code != "unauthorized" {
		t.Errorf("unknown token: status=%d code=%q", status, code)
	}
	if err := d.Registry.RevokeDevice(device.ID); err != nil {
		t.Fatal(err)
	}
	if status, code, _ := call(token, http.MethodGet, "/api/v1/devices", ""); status != http.StatusUnauthorized || code != "unauthorized" {
		t.Errorf("revoked token: status=%d code=%q", status, code)
	}
}
