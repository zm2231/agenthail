package daemon

import (
	"context"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/testkit"
	"github.com/zm2231/agenthail/internal/uiconf"
)

func uiEvents(d *Daemon) []string {
	backlog, follower, _ := d.events.subscribe(0)
	follower.Cancel()
	var revs []string
	for _, event := range backlog {
		if event.Type == "ui.changed" {
			revs = append(revs, string(event.Data))
		}
	}
	return revs
}

func TestUIAPIReadsChangesAndUndoes(t *testing.T) {
	d, _, _, _, _ := daemonFixture(t)
	api := signinAPIClient{t: t, handler: dashboardRouter(d), token: "secret"}

	var view uiView
	if code := api.do(http.MethodGet, "/api/v1/ui?class=mac", "", &view); code != http.StatusOK {
		t.Fatalf("get status=%d", code)
	}
	if view.Values["theme"] != "system" || view.Values["background"] != "image: art/field-dark.jpg" || view.Values["background.light"] != "image: art/field-light.jpg" || view.Chosen["background"] != uiconf.DefaultBackground || len(view.Overrides) != 0 || len(view.Problems) != 0 {
		t.Fatalf("initial view = %+v", view)
	}
	first := view.Rev

	var refused signinAPIError
	if code := api.do(http.MethodPost, "/api/v1/ui", `{"action":"set","set":["theme = dark","glass.blur = lots"]}`, &refused); code != http.StatusUnprocessableEntity || !strings.Contains(refused.Error.Message, "glass.blur") {
		t.Fatalf("bad set: status=%d %+v", code, refused)
	}

	var problems struct {
		Error    struct{ Code string } `json:"error"`
		Problems []uiconf.Problem      `json:"problems"`
	}
	if code := api.do(http.MethodPost, "/api/v1/ui", `{"action":"write","text":"version = 1\ntheme = sepia\n"}`, &problems); code != http.StatusUnprocessableEntity || problems.Error.Code != "ui_problems" || len(problems.Problems) != 1 || problems.Problems[0].Line != 2 {
		t.Fatalf("bad write: status=%d %+v", code, problems)
	}
	var unchanged uiView
	if api.do(http.MethodGet, "/api/v1/ui?class=mac", "", &unchanged); unchanged.Rev != first || strings.Contains(unchanged.Text, "sepia") {
		t.Fatalf("refused write changed ui.conf: rev %s -> %s", first, unchanged.Rev)
	}

	if code := api.do(http.MethodPost, "/api/v1/ui?class=phone", `{"action":"set","set":["theme = dark","texture@phone = grain"],"message":"Dark phone with grain"}`, &view); code != http.StatusOK {
		t.Fatalf("set status=%d", code)
	}
	if view.Values["theme"] != "dark" || view.Values["texture"] != "grain" || view.Change == nil || view.Change.Author != uiconf.Person || view.Change.Message != "Dark phone with grain" {
		t.Fatalf("after set = %+v change=%+v", view.Values, view.Change)
	}
	if view.Overrides["texture"] != "phone" || view.Chosen["texture"] != "grain" {
		t.Fatalf("phone overrides = %v chosen texture %q", view.Overrides, view.Chosen["texture"])
	}
	var mac uiView
	if code := api.do(http.MethodGet, "/api/v1/ui?class=mac", "", &mac); code != http.StatusOK || mac.Values["texture"] != "none" || mac.Overrides["texture"] != "" {
		t.Fatalf("mac texture = %v overrides %v (status %d)", mac.Values["texture"], mac.Overrides, code)
	}
	view = mac
	if events := uiEvents(d); len(events) != 1 || !strings.Contains(events[0], view.Rev) {
		t.Fatalf("ui.changed events = %v, want one for %s", events, view.Rev)
	}

	var log struct {
		Entries []uiconf.Entry `json:"entries"`
	}
	if code := api.do(http.MethodGet, "/api/v1/ui/log", "", &log); code != http.StatusOK || len(log.Entries) != 2 {
		t.Fatalf("log status=%d entries=%+v", code, log.Entries)
	}

	if code := api.do(http.MethodPost, "/api/v1/ui?class=mac", `{"action":"undo"}`, nil); code != http.StatusUnprocessableEntity {
		t.Fatalf("undo naming no revision: status=%d", code)
	}
	target := log.Entries[0].Rev
	if code := api.do(http.MethodPost, "/api/v1/ui?class=mac", `{"action":"undo","rev":"`+target+`"}`, &view); code != http.StatusOK {
		t.Fatalf("undo status=%d", code)
	}
	if view.Values["theme"] != "system" || view.Change == nil || view.Change.Message != "Undo Dark phone with grain" || !strings.HasPrefix(view.Change.Reverts, target) || view.Rev == first {
		t.Fatalf("after undo = %+v change=%+v", view.Values, view.Change)
	}
	if code := api.do(http.MethodGet, "/api/v1/ui/log", "", &log); code != http.StatusOK || !strings.HasPrefix(log.Entries[0].Reverts, target) || log.Entries[1].Reverts != "" || log.Entries[0].Root || !log.Entries[len(log.Entries)-1].Root {
		t.Fatalf("log after undo status=%d entries=%+v", code, log.Entries)
	}
}

func TestUIAPIScopesAndBackgroundPaths(t *testing.T) {
	d, r, _, _, _ := daemonFixture(t)
	handler := dashboardRouter(d)
	pairing, err := r.CreateDevicePairing("Phone", []string{"read"}, time.Minute)
	if err != nil {
		t.Fatal(err)
	}
	_, token, err := r.CompleteDevicePairing(pairing.Secret, "Phone", "")
	if err != nil {
		t.Fatal(err)
	}
	reader := signinAPIClient{t: t, handler: handler, token: token}
	if code := reader.do(http.MethodGet, "/api/v1/ui?class=phone", "", nil); code != http.StatusOK {
		t.Fatalf("read-scope get status=%d", code)
	}
	if code := reader.do(http.MethodPost, "/api/v1/ui", `{"action":"set","set":["theme = dark"]}`, nil); code != http.StatusUnauthorized {
		t.Fatalf("read-scope post status=%d, want 401", code)
	}
	if code := reader.do(http.MethodPost, "/api/v1/ui/background?name=wall.png", "png bytes", nil); code != http.StatusUnauthorized {
		t.Fatalf("read-scope upload status=%d, want 401", code)
	}
	owner := signinAPIClient{t: t, handler: handler, token: "secret"}
	for _, path := range []string{"ui.conf", "../registry.db", "backgrounds/../ui.conf", "art/../ui.conf"} {
		if code := owner.do(http.MethodGet, "/api/v1/ui/background?path="+path, "", nil); code != http.StatusBadRequest {
			t.Errorf("background %q status=%d, want 400", path, code)
		}
	}

	var uploaded struct {
		Path string `json:"path"`
	}
	if code := owner.do(http.MethodPost, "/api/v1/ui/background?name=wall.PNG", "png bytes", &uploaded); code != http.StatusOK || !strings.HasPrefix(uploaded.Path, "backgrounds/") || !strings.HasSuffix(uploaded.Path, ".png") {
		t.Fatalf("upload status=%d path=%q", code, uploaded.Path)
	}
	if code := owner.do(http.MethodPost, "/api/v1/ui?class=mac", `{"action":"set","set":["background = image: `+uploaded.Path+`"]}`, nil); code != http.StatusOK {
		t.Fatalf("setting the uploaded image status=%d", code)
	}
	served := httptest.NewRecorder()
	request := httptest.NewRequest(http.MethodGet, "/api/v1/ui/background?path="+uploaded.Path, nil)
	request.Header.Set("Authorization", "Bearer secret")
	handler.ServeHTTP(served, request)
	if served.Code != http.StatusOK || served.Body.String() != "png bytes" {
		t.Fatalf("uploaded image served %d %q", served.Code, served.Body.String())
	}
	var refused signinAPIError
	if code := owner.do(http.MethodPost, "/api/v1/ui/background?name=notes.txt", "text", &refused); code != http.StatusUnprocessableEntity || refused.Error.Code != "background_refused" {
		t.Fatalf("non-image upload status=%d %+v", code, refused)
	}
	for _, name := range []string{"notes.txt", "wall.png"} {
		body := &countingReader{}
		oversized := httptest.NewRequest(http.MethodPost, "/api/v1/ui/background?name="+name, body)
		oversized.ContentLength = 40 << 20
		oversized.Header.Set("Authorization", "Bearer secret")
		refusal := httptest.NewRecorder()
		handler.ServeHTTP(refusal, oversized)
		if refusal.Code != http.StatusUnprocessableEntity || body.read != 0 {
			t.Fatalf("40 MB %s upload status=%d after reading %d bytes, want a refusal before reading", name, refusal.Code, body.read)
		}
	}

	var presets struct {
		Presets []uiconf.Choice `json:"presets"`
	}
	if code := reader.do(http.MethodGet, "/api/v1/ui/presets", "", &presets); code != http.StatusOK || len(presets.Presets) != len(uiconf.ArtNames)+len(uiconf.PresetNames) || presets.Presets[0] != (uiconf.Choice{Value: uiconf.DefaultBackground, Name: "Field", Dark: "image: art/field-dark.jpg", Light: "image: art/field-light.jpg"}) {
		t.Fatalf("presets status=%d %+v", code, presets.Presets)
	}

	art := httptest.NewRecorder()
	request = httptest.NewRequest(http.MethodGet, "/api/v1/ui/background?path=art/tide-dark.jpg", nil)
	request.Header.Set("Authorization", "Bearer secret")
	handler.ServeHTTP(art, request)
	if art.Code != http.StatusOK || art.Header().Get("Content-Type") != "image/jpeg" || art.Header().Get("ETag") == "" || strings.Contains(art.Header().Get("Cache-Control"), "immutable") {
		t.Fatalf("built-in picture: %d %v", art.Code, art.Header())
	}
	again := httptest.NewRecorder()
	request = httptest.NewRequest(http.MethodGet, "/api/v1/ui/background?path=art/tide-dark.jpg", nil)
	request.Header.Set("Authorization", "Bearer secret")
	request.Header.Set("If-None-Match", art.Header().Get("ETag"))
	handler.ServeHTTP(again, request)
	if again.Code != http.StatusNotModified {
		t.Fatalf("an unchanged built-in picture was sent again: %d", again.Code)
	}
}

func TestWatchUICommitsHandEditsAndAnnouncesThem(t *testing.T) {
	d, _, _, _, _ := daemonFixture(t)
	store, err := d.ui.open()
	if err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithCancel(context.Background())
	done := make(chan struct{})
	go func() {
		defer close(done)
		d.watchUI(ctx)
	}()
	defer func() {
		cancel()
		<-done
	}()
	testkit.Eventually(t, "the condition", 10*time.Second, func() bool {
		d.ui.mu.Lock()
		defer d.ui.mu.Unlock()
		return d.ui.published != ""
	})
	// Both edits share one modification time and size, as two edits in one
	// tick of a coarse file system clock do. Each lands whole, as an editor's
	// save over the file does.
	tick := time.Now().Add(time.Minute)
	handEdit := func(text string) {
		t.Helper()
		staged := store.Path() + ".saving"
		if err := os.WriteFile(staged, []byte(text), 0o600); err != nil {
			t.Fatal(err)
		}
		if err := os.Chtimes(staged, tick, tick); err != nil {
			t.Fatal(err)
		}
		if err := os.Rename(staged, store.Path()); err != nil {
			t.Fatal(err)
		}
	}
	handEdit("version = 1\ntheme = light\n")
	testkit.Eventually(t, "the first hand edit announced", 10*time.Second, func() bool { return len(uiEvents(d)) == 1 })
	entries, err := store.Log(1)
	if err != nil || len(entries) != 1 || entries[0].Author != uiconf.Person || entries[0].Message != "Edited by hand" {
		t.Fatalf("latest commit = %+v, %v", entries, err)
	}
	handEdit("version = 1\ntheme = night\n")
	testkit.Eventually(t, "the second hand edit announced", 10*time.Second, func() bool { return len(uiEvents(d)) == 2 })
}

type countingReader struct{ read int }

func (c *countingReader) Read(p []byte) (int, error) {
	c.read += len(p)
	return len(p), nil
}

func TestUIAPIServesTextColoursForTheAskingDevice(t *testing.T) {
	d, _, _, _, _ := daemonFixture(t)
	api := signinAPIClient{t: t, handler: dashboardRouter(d), token: "secret"}

	var view uiView
	if code := api.do(http.MethodPost, "/api/v1/ui?class=phone", `{"action":"set","set":["color.faint@phone = #303030/#e0e0e0","color.link = accent","theme.accent = #1b2a6b"]}`, &view); code != http.StatusOK {
		t.Fatalf("set status=%d", code)
	}
	for _, role := range uiconf.TextRoles {
		if color, ok := view.Colors[role]; !ok || color.Dark == "" || color.Light == "" || color.Increased == nil {
			t.Fatalf("phone colours lack %s: %+v", role, view.Colors)
		}
	}
	faint := view.Colors["faint"]
	if faint.Dark == "#303030" || faint.Light == "#e0e0e0" || len(faint.Lifted) == 0 {
		t.Fatalf("an unreadable phone colour was served as chosen: %+v", faint)
	}
	if view.Colors["link"].Dark != view.Colors["accent"].Dark {
		t.Fatalf("link does not follow the accent: %+v vs %+v", view.Colors["link"], view.Colors["accent"])
	}

	var mac uiView
	if code := api.do(http.MethodGet, "/api/v1/ui?class=mac", "", &mac); code != http.StatusOK {
		t.Fatalf("mac status=%d", code)
	}
	if mac.Colors["faint"].Dark == faint.Dark {
		t.Fatalf("a phone line reached the mac: %+v", mac.Colors["faint"])
	}

	recorder := httptest.NewRecorder()
	dashboardRouter(d).ServeHTTP(recorder, httptest.NewRequest(http.MethodGet, "/palette.css", nil))
	if recorder.Code != http.StatusOK || !strings.Contains(recorder.Body.String(), "--color-body:") || !strings.HasPrefix(recorder.Header().Get("Content-Type"), "text/css") {
		t.Fatalf("palette.css status=%d type=%q body=%q", recorder.Code, recorder.Header().Get("Content-Type"), recorder.Body.String())
	}
}

func TestUISetOfOneKeyLeavesARemovedKeyAndHandEditsAlone(t *testing.T) {
	d, _, _, _, _ := daemonFixture(t)
	store, err := d.ui.open()
	if err != nil {
		t.Fatal(err)
	}
	hand := "version = 1\nglass.sidebar.opacity@mac = 0.2\nglass.blur@mac = 0\nglass.opacity@mac = 0\n"
	if err := os.WriteFile(store.Path(), []byte(hand), 0o600); err != nil {
		t.Fatal(err)
	}
	api := signinAPIClient{t: t, handler: dashboardRouter(d), token: "secret"}
	var view uiView
	if code := api.do(http.MethodPost, "/api/v1/ui?class=mac&device=Studio", `{"action":"set","set":["text.scale@device:Studio = 1.2"],"message":"Text size 120%"}`, &view); code != http.StatusOK {
		t.Fatalf("set status=%d", code)
	}
	written, err := os.ReadFile(store.Path())
	if err != nil {
		t.Fatal(err)
	}
	if !strings.HasPrefix(string(written), hand) || !strings.Contains(string(written), "text.scale@device:Studio = 1.2") {
		t.Fatalf("the set changed more than its own line:\n%s", written)
	}
	entries, err := store.Log(2)
	if err != nil || len(entries) != 2 || entries[0].Message != "Text size 120%" || entries[1].Author != uiconf.Person {
		t.Fatalf("history %+v, %v", entries, err)
	}
	if _, _, err := store.Undo(entries[0].Rev, "test"); err != nil {
		t.Fatal(err)
	}
	undone, _ := os.ReadFile(store.Path())
	if string(undone) != hand {
		t.Fatalf("undoing the set did not leave the hand edit as it was:\n%s", undone)
	}
}
