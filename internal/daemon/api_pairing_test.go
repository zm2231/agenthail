package daemon

import (
	"bytes"
	"encoding/base64"
	"encoding/json"
	"image/png"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
)

func browserPairingHandler(t *testing.T, d *Daemon) http.Handler {
	t.Helper()
	handler := d.dashboardHandler(&dashboardServer{token: "bootstrap-secret", devices: d.Registry})
	cookie := browserCookie(t, d.Registry)
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		r.AddCookie(cookie)
		handler.ServeHTTP(w, r)
	})
}

func pairingRequest(t *testing.T, handler http.Handler, method, path, body string) *httptest.ResponseRecorder {
	t.Helper()
	request := httptest.NewRequest(method, path, strings.NewReader(body))
	request.Host = "agenthail.example.ts.net:7412"
	request.Header.Set("X-Forwarded-Proto", "https")
	response := httptest.NewRecorder()
	handler.ServeHTTP(response, request)
	return response
}

func TestAPIV1PairingCodeReportsTheDeviceThatUsedItAndNamesThisHost(t *testing.T) {
	pairingRemoteAccess(t)
	d, _, _, _, _ := daemonFixture(t)
	d.setHostIdentity(registry.HostIdentity{ID: "h0123456789ab", Name: "server"})
	handler := browserPairingHandler(t, d)

	created := pairingRequest(t, handler, http.MethodPost, "/api/v1/pairings", `{"name":"Phone","scopes":["read","control"],"qr":true}`)
	if created.Code != http.StatusCreated {
		t.Fatalf("create status=%d body=%s", created.Code, created.Body.String())
	}
	var pairing struct {
		ID         string `json:"id"`
		Secret     string `json:"secret"`
		PairingURL string `json:"pairingURL"`
		QR         string `json:"qr"`
	}
	if err := json.Unmarshal(created.Body.Bytes(), &pairing); err != nil {
		t.Fatal(err)
	}
	encoded, ok := strings.CutPrefix(pairing.QR, "data:image/png;base64,")
	if !ok {
		t.Fatalf("qr=%.40q, want a PNG data URL", pairing.QR)
	}
	image, err := base64.StdEncoding.DecodeString(encoded)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := png.Decode(bytes.NewReader(image)); err != nil {
		t.Fatalf("the pairing QR is not a PNG: %v", err)
	}
	if plain := pairingRequest(t, handler, http.MethodPost, "/api/v1/pairings", `{"name":"Phone","scopes":["read"]}`); strings.Contains(plain.Body.String(), `"qr"`) {
		t.Fatalf("a pairing that asked for no QR carried one: %s", plain.Body.String())
	}

	status := func() registry.DevicePairingStatus {
		t.Helper()
		response := pairingRequest(t, handler, http.MethodGet, "/api/v1/pairings?id="+pairing.ID, "")
		if response.Code != http.StatusOK {
			t.Fatalf("status code=%d body=%s", response.Code, response.Body.String())
		}
		var status registry.DevicePairingStatus
		if err := json.Unmarshal(response.Body.Bytes(), &status); err != nil {
			t.Fatal(err)
		}
		return status
	}
	if pending := status(); pending.State != registry.PairingPending || pending.Device != nil {
		t.Fatalf("before pairing=%+v", pending)
	}

	completeBody, _ := json.Marshal(map[string]string{"secret": pairing.Secret, "name": "My iPhone"})
	completed := httptest.NewRecorder()
	handler.ServeHTTP(completed, httptest.NewRequest(http.MethodPost, "/api/v1/pair", bytes.NewReader(completeBody)))
	if completed.Code != http.StatusCreated {
		t.Fatalf("complete status=%d body=%s", completed.Code, completed.Body.String())
	}
	var answer struct {
		Device registry.Device `json:"device"`
		Host   struct {
			ID   string `json:"id"`
			Name string `json:"name"`
		} `json:"host"`
	}
	if err := json.Unmarshal(completed.Body.Bytes(), &answer); err != nil {
		t.Fatal(err)
	}
	if answer.Host.ID != "h0123456789ab" || answer.Host.Name != "server" {
		t.Fatalf("pairing named host %+v, want h0123456789ab server", answer.Host)
	}
	paired := status()
	if paired.State != registry.PairingPaired || paired.Device == nil || paired.Device.ID != answer.Device.ID || paired.Device.Name != "My iPhone" {
		t.Fatalf("after pairing=%+v, want device %s", paired, answer.Device.ID)
	}

	if missing := pairingRequest(t, handler, http.MethodGet, "/api/v1/pairings?id=no-such-pairing", ""); missing.Code != http.StatusNotFound || !strings.Contains(missing.Body.String(), "pairing_not_found") {
		t.Fatalf("unknown pairing code=%d body=%s", missing.Code, missing.Body.String())
	}
}

func TestAPIV1PairingCodeNobodyUsedExpires(t *testing.T) {
	d, reg, _, _, _ := daemonFixture(t)
	handler := browserPairingHandler(t, d)
	pairing, err := reg.CreateDevicePairing("Phone", []string{"read", "control"}, time.Millisecond)
	if err != nil {
		t.Fatal(err)
	}
	time.Sleep(5 * time.Millisecond)
	response := pairingRequest(t, handler, http.MethodGet, "/api/v1/pairings?id="+pairing.ID, "")
	var status registry.DevicePairingStatus
	if err := json.Unmarshal(response.Body.Bytes(), &status); err != nil || status.State != registry.PairingExpired {
		t.Fatalf("status=%+v err=%v body=%s", status, err, response.Body.String())
	}
}

func TestAPIV1PairingCodeEndedByCancelOrANewerCodePairsNoDevice(t *testing.T) {
	pairingRemoteAccess(t)
	d, reg, _, _, _ := daemonFixture(t)
	handler := browserPairingHandler(t, d)
	type code struct {
		ID     string `json:"id"`
		Secret string `json:"secret"`
	}
	issue := func(scopes string) code {
		t.Helper()
		response := pairingRequest(t, handler, http.MethodPost, "/api/v1/pairings", `{"name":"Phone","scopes":`+scopes+`}`)
		if response.Code != http.StatusCreated {
			t.Fatalf("create status=%d body=%s", response.Code, response.Body.String())
		}
		var created code
		if err := json.Unmarshal(response.Body.Bytes(), &created); err != nil {
			t.Fatal(err)
		}
		return created
	}
	claim := func(secret string) *httptest.ResponseRecorder {
		t.Helper()
		body, _ := json.Marshal(map[string]string{"secret": secret, "name": "Late iPhone", "hostId": "h0123456789ab"})
		response := httptest.NewRecorder()
		handler.ServeHTTP(response, httptest.NewRequest(http.MethodPost, "/api/v1/pair", bytes.NewReader(body)))
		return response
	}
	state := func(id string) string {
		t.Helper()
		var status registry.DevicePairingStatus
		if err := json.Unmarshal(pairingRequest(t, handler, http.MethodGet, "/api/v1/pairings?id="+id, "").Body.Bytes(), &status); err != nil {
			t.Fatal(err)
		}
		return status.State
	}
	devices := func() int {
		t.Helper()
		listed, err := reg.ListDevices(true)
		if err != nil {
			t.Fatal(err)
		}
		paired := 0
		for _, device := range listed {
			if !device.Browser {
				paired++
			}
		}
		return paired
	}

	cancelled := issue(`["read","control"]`)
	if response := pairingRequest(t, handler, http.MethodDelete, "/api/v1/pairings?id="+cancelled.ID, ""); response.Code != http.StatusOK || !strings.Contains(response.Body.String(), `"cancelled"`) {
		t.Fatalf("cancel status=%d body=%s", response.Code, response.Body.String())
	}
	if again := pairingRequest(t, handler, http.MethodDelete, "/api/v1/pairings?id="+cancelled.ID, ""); again.Code != http.StatusOK {
		t.Fatalf("cancelling twice status=%d body=%s", again.Code, again.Body.String())
	}
	if refused := claim(cancelled.Secret); refused.Code != http.StatusGone || !strings.Contains(refused.Body.String(), "pairing_cancelled") {
		t.Fatalf("claim after cancel status=%d body=%s", refused.Code, refused.Body.String())
	}
	if got := state(cancelled.ID); got != registry.PairingCancelled {
		t.Fatalf("cancelled code state=%q", got)
	}

	invite := issue(`["read","control","host"]`)
	replaced := issue(`["read","control"]`)
	controlOnly := issue(`["control"]`)
	current := issue(`["read","control"]`)
	if refused := claim(replaced.Secret); refused.Code != http.StatusGone || !strings.Contains(refused.Body.String(), "pairing_cancelled") {
		t.Fatalf("claim of a replaced code status=%d body=%s", refused.Code, refused.Body.String())
	}
	if devices() != 0 {
		t.Fatalf("a refused claim added a device")
	}
	for _, still := range []code{invite, controlOnly, current} {
		if got := state(still.ID); got != registry.PairingPending {
			t.Fatalf("code %s state=%q, want pending: only a code with the same scopes is replaced, and host invites never are", still.ID, got)
		}
	}
	for _, used := range []code{invite, current} {
		if paired := claim(used.Secret); paired.Code != http.StatusCreated {
			t.Fatalf("claim status=%d body=%s", paired.Code, paired.Body.String())
		}
	}
	if used := pairingRequest(t, handler, http.MethodDelete, "/api/v1/pairings?id="+current.ID, ""); used.Code != http.StatusConflict || state(current.ID) != registry.PairingPaired {
		t.Fatalf("cancel after use status=%d body=%s", used.Code, used.Body.String())
	}
	if missing := pairingRequest(t, handler, http.MethodDelete, "/api/v1/pairings?id=no-such-pairing", ""); missing.Code != http.StatusNotFound {
		t.Fatalf("cancel unknown status=%d", missing.Code)
	}
	if devices() != 2 {
		t.Fatalf("devices=%d, want the host and the phone from the current code", devices())
	}
}
