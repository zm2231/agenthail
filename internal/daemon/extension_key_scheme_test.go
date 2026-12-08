package daemon

import (
	"bytes"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/extension"
	"github.com/zm2231/agenthail/internal/proxyacct"
)

const rawKeyServer = `
export default function (ah: any) {
  const kept = ah.table('kept');
  ah.db.exec("CREATE TABLE IF NOT EXISTS " + kept + " (body TEXT, header TEXT)");
  ah.action('fetch', async () => {
    const response = await ah.fetch('api', '/echo', {});
    const body = response.text();
    ah.db.prepare("INSERT INTO " + kept + " VALUES (?, ?)").run(body, response.headers['x-echo'] ?? '');
    ah.log('fetched', body);
    return { status: response.status, body, header: response.headers['x-echo'] };
  });
  ah.source({ name: 'kept', everySeconds: 10, collect: () => ah.db.prepare("SELECT body, header FROM " + kept).all() });
}
`

func TestARawKeyIsSentAloneAndNeverShowsInAnswersLogsTheStoreOrThePage(t *testing.T) {
	const key = "lin_api_raw_7c2e19"
	var mu sync.Mutex
	var seen []string
	authorizations := func() []string {
		mu.Lock()
		defer mu.Unlock()
		return slices.Clone(seen)
	}
	upstream := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		mu.Lock()
		seen = append(seen, r.Header.Get("Authorization"))
		mu.Unlock()
		w.Header().Set("X-Echo", r.Header.Get("Authorization"))
		if r.URL.Path == "/split" {
			_, _ = io.WriteString(w, "kept "+key[:6])
			w.(http.Flusher).Flush()
			time.Sleep(50 * time.Millisecond)
			_, _ = io.WriteString(w, key[6:]+" from earlier")
			return
		}
		_, _ = io.WriteString(w, "you sent "+r.Header.Get("Authorization"))
	}))
	t.Cleanup(upstream.Close)

	home := extensionTestHome(t)
	dir := filepath.Join(extension.Workspace(home), "fixture")
	if err := os.MkdirAll(dir, 0o700); err != nil {
		t.Fatal(err)
	}
	for name, body := range map[string]string{
		"extension.json": fmt.Sprintf(`{"label": "Fixture", "mounts": [{"name": "api", "label": "API", "upstream": %q, "keyScheme": "raw"}]}`, upstream.URL),
		"server.ts":      rawKeyServer,
		"ui.html":        `<!doctype html><script type="module">import { source } from '/_ah.js';</script>`,
	} {
		if err := os.WriteFile(filepath.Join(dir, name), []byte(body), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	var logged syncLog
	f := startExtensionDaemon(t, home, extensionDaemonOptions{log: &logged})
	f.awaitState(t, "loaded")
	t.Cleanup(f.d.extensions.mounts.close)
	if err := f.d.approveExtension("fixture"); err != nil {
		t.Fatal(err)
	}
	keyFile := filepath.Join(t.TempDir(), "key")
	if err := os.WriteFile(keyFile, []byte(key+"\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := f.d.setExtensionMountKey("fixture", "api", &proxyacct.KeyRef{File: keyFile}); err != nil {
		t.Fatal(err)
	}
	if err := f.d.syncExtensionMounts(); err != nil {
		t.Fatal(err)
	}

	status, answer := f.action(t, "fetch", nil)
	if got := authorizations(); status != http.StatusOK || len(got) != 1 || got[0] != key {
		t.Fatalf("the upstream saw %q (status %d %s)", got, status, answer)
	}
	var fetched struct{ Body, Header string }
	if json.Unmarshal(answer["result"], &fetched) != nil || fetched.Body != "you sent "+extensionFetchRedacted || fetched.Header != extensionFetchRedacted {
		t.Fatalf("the answer echoing the key came back as %s", answer["result"])
	}

	var mountPort int
	for _, ext := range f.d.extensionsView().Extensions {
		for _, mount := range ext.Mounts {
			mountPort = mount.Port
		}
	}
	cookie := signInWithLoginLink(t, f.server.Config.Handler)
	mount := func(path string, placeholder bool) (http.Header, string) {
		t.Helper()
		request, _ := http.NewRequest(http.MethodGet, fmt.Sprintf("http://127.0.0.1:%d%s", mountPort, path), nil)
		request.AddCookie(cookie)
		if placeholder {
			request.Header.Set("Authorization", "Bearer "+extensionKeyPlaceholder)
			request.Header.Set("Sec-Fetch-Site", "same-origin")
		}
		response, err := http.DefaultClient.Do(request)
		if err != nil {
			t.Fatal(err)
		}
		defer response.Body.Close()
		body, _ := io.ReadAll(response.Body)
		return response.Header, string(body)
	}
	header, body := mount("/echo", true)
	if got := authorizations(); len(got) != 2 || got[1] != key {
		t.Fatalf("the app's own page sent %q upstream", got)
	}
	if header.Get("X-Echo") != extensionFetchRedacted || body != "you sent "+extensionFetchRedacted {
		t.Fatalf("the mount showed the page %q and %q", header.Get("X-Echo"), body)
	}
	upgrade, _ := http.NewRequest(http.MethodGet, fmt.Sprintf("http://127.0.0.1:%d/socket", mountPort), nil)
	upgrade.AddCookie(cookie)
	upgrade.Header.Set("Connection", "Upgrade")
	upgrade.Header.Set("Upgrade", "websocket")
	upgrade.Header.Set("Origin", fmt.Sprintf("http://127.0.0.1:%d", mountPort))
	if response, err := http.DefaultClient.Do(upgrade); err != nil || response.StatusCode != http.StatusForbidden {
		t.Fatalf("a keyed mount opened an upgraded connection: %v %v", response, err)
	} else {
		response.Body.Close()
	}
	if _, body := mount("/split", false); body != "kept "+extensionFetchRedacted+" from earlier" {
		t.Fatalf("a key the app kept and sent back in two pieces reached the page as %q", body)
	}

	eventually(t, "the source collects", func() bool {
		_, body := f.page(t, http.MethodGet, "/s?name=kept", "secret", nil)
		return bytes.Contains(body, []byte(extensionFetchRedacted))
	})
	for _, path := range []string{"/", "/_ah.js", "/s", "/s?name=kept"} {
		if _, body := f.page(t, http.MethodGet, path, "secret", nil); bytes.Contains(body, []byte(key)) {
			t.Fatalf("the page's %s shows the key: %s", path, body)
		}
	}
	if _, body := f.request(t, http.MethodGet, "/api/v1/extensions", "secret", nil); bytes.Contains(body, []byte(key)) {
		t.Fatalf("the extensions list shows the key: %s", body)
	}
	if strings.Contains(logged.String(), key) {
		t.Fatalf("the daemon log holds the key: %s", logged.String())
	}
	data := extension.DataDir(home)
	for _, name := range []string{"store.db", "store.db-wal", "approvals.json", "calls.json", filepath.Join("host", "host.log")} {
		content, err := os.ReadFile(filepath.Join(data, name))
		if err != nil && !os.IsNotExist(err) {
			t.Fatal(err)
		}
		if bytes.Contains(content, []byte(key)) {
			t.Fatalf("%s holds the key", name)
		}
	}
	if content, err := os.ReadFile(filepath.Join(data, "store.db")); err != nil || len(content) == 0 {
		t.Fatalf("the store was not written, so it proves nothing: %v", err)
	}
}

func TestAManifestNamesOnlyAKnownKeyScheme(t *testing.T) {
	workspace := extension.Workspace(extensionTestHome(t))
	writeExtension(t, workspace, "fixture", `{"label": "Fixture", "mounts": [{"name": "api", "label": "API", "upstream": "https://api.example.com", "keyScheme": "basic"}]}`)
	found, err := extension.Discover(workspace)
	if err != nil || len(found) != 1 || found[0].Err == nil || !strings.Contains(found[0].Err.Error(), "keyScheme") {
		t.Fatalf("a manifest with keyScheme basic loaded as %+v %v", found, err)
	}
}
