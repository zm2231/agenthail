package daemon

import (
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/testkit"
	"github.com/zm2231/agenthail/internal/voice"
)

func TestACallLogIsReadableOnlyByPairedCallers(t *testing.T) {
	d, _, _, _, _ := daemonFixture(t)
	native := d.dashboardHandler(&dashboardServer{token: "fixture-token"})
	for _, path := range []string{"/api/v1/voice/log?attemptId=a1", "/api/v1/voice/calls"} {
		cookieOnly := httptest.NewRequest(http.MethodGet, path, nil)
		cookieOnly.AddCookie(browserCookie(t, d.Registry))
		w := httptest.NewRecorder()
		native.ServeHTTP(w, cookieOnly)
		if w.Code != http.StatusUnauthorized {
			t.Fatalf("a dashboard cookie read %s without a device bearer: %d", path, w.Code)
		}
	}
	calls := httptest.NewRequest(http.MethodGet, "/api/v1/voice/calls", nil)
	calls.Header.Set("Authorization", "Bearer fixture-token")
	w := httptest.NewRecorder()
	native.ServeHTTP(w, calls)
	if w.Code != http.StatusOK || w.Header().Get("Cache-Control") != "no-store" {
		t.Fatalf("a paired device listing calls: %d %q %s", w.Code, w.Header().Get("Cache-Control"), w.Body.String())
	}
	dashboard := dashboardRouter(d)
	for _, path := range []string{"/api/voice/log?attemptId=a1", "/api/voice/calls"} {
		w := httptest.NewRecorder()
		dashboard.ServeHTTP(w, httptest.NewRequest(http.MethodGet, path, nil))
		if w.Code != http.StatusUnauthorized {
			t.Fatalf("the dashboard served %s without its cookie: %d", path, w.Code)
		}
	}
	withCookie := httptest.NewRequest(http.MethodGet, "/api/voice/calls", nil)
	withCookie.AddCookie(browserCookie(t, d.Registry))
	w = httptest.NewRecorder()
	dashboard.ServeHTTP(w, withCookie)
	if w.Code != http.StatusOK {
		t.Fatalf("the dashboard listing calls with its cookie: %d %s", w.Code, w.Body.String())
	}
}

func TestACallLogPagesFromAnySequenceOverHTTP(t *testing.T) {
	s := voice.New(filepath.Join(t.TempDir(), "voice", "operator.json"), ownerFixtureProvider{}, nil)
	t.Cleanup(s.Close)
	web := dashboardVoiceHandler(s, "fixture-token")
	for _, body := range []string{`{"action":"prepare"}`, `{"action":"start","attemptId":"web-attempt","sdp":"v=0 web"}`} {
		r := httptest.NewRequest(http.MethodPost, "/api/voice", strings.NewReader(body))
		r.Header.Set("Content-Type", "application/json")
		w := httptest.NewRecorder()
		web(w, r)
		if w.Code != http.StatusOK {
			t.Fatalf("%s: %d %s", body, w.Code, w.Body.String())
		}
	}
	get := func(h http.HandlerFunc, query string) (int, []byte) {
		w := httptest.NewRecorder()
		h(w, httptest.NewRequest(http.MethodGet, "/api/v1/voice/log?"+query, nil))
		return w.Code, w.Body.Bytes()
	}
	logs := voiceLogHandler(s)
	var page voice.LogPage
	testkit.Eventually(t, "the call's first entry", 2*time.Second, func() bool {
		code, body := get(logs, "attemptId=web-attempt&after=0&limit=1")
		return code == http.StatusOK && json.Unmarshal(body, &page) == nil && len(page.Entries) == 1
	})
	if page.AttemptID != "web-attempt" || page.Entries[0].Seq != 1 || page.Entries[0].Event.Method != "voice/call/started" || page.Ended {
		t.Fatalf("first page: %+v", page)
	}
	if code, body := get(logs, "attemptId=web-attempt&after=1"); code != http.StatusOK || json.Unmarshal(body, &page) != nil || len(page.Entries) != 0 {
		t.Fatalf("a page past the end: %d %s", code, body)
	}
	if code, _ := get(logs, "attemptId=another-call"); code != http.StatusNotFound {
		t.Fatalf("a call without a log: %d", code)
	}
	if code, _ := get(logs, "attemptId=web-attempt&after=soon"); code != http.StatusBadRequest {
		t.Fatalf("a sequence that is not a number: %d", code)
	}
	code, body := get(voiceCallsHandler(s), "")
	var listed struct{ Calls []voice.CallSummary }
	if code != http.StatusOK || json.Unmarshal(body, &listed) != nil || len(listed.Calls) != 1 || listed.Calls[0].AttemptID != "web-attempt" || listed.Calls[0].Ended {
		t.Fatalf("calls: %d %s", code, body)
	}
}
