package daemon

import (
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
)

func unusedPairingCodes(t *testing.T, reg *registry.Registry) []string {
	t.Helper()
	rows, err := reg.WriteDB().Query(`SELECT scopes FROM device_pairings WHERE consumed_at=''`)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	var scopes []string
	for rows.Next() {
		var scope string
		if err := rows.Scan(&scope); err != nil {
			t.Fatal(err)
		}
		scopes = append(scopes, scope)
	}
	return scopes
}

func dashboardCall(t *testing.T, handler http.Handler, method, path, token, body string) *httptest.ResponseRecorder {
	t.Helper()
	request := httptest.NewRequest(method, path, strings.NewReader(body))
	request.Header.Set("Authorization", "Bearer "+token)
	request.Host = "127.0.0.1:7412"
	response := httptest.NewRecorder()
	handler.ServeHTTP(response, request)
	return response
}

func TestAnAgentsHostInviteAsksThePersonAndOnlyTheirAllowMakesTheLink(t *testing.T) {
	d, reg, root, _ := mcpSocketDaemon(t)
	remoteAccessOn(t)
	stop, err := d.StartLocalSocket()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(stop)
	registerClaude(t, reg, "claude-one")
	agent := &relayedSession{record: filepath.Join(root, "sessions", strconv.Itoa(os.Getppid())+".json")}
	agent.writeFor(t, os.Getppid(), "claude-one", true)

	invite := map[string]any{"name": "Agenthail host", "scopes": []string{"read", "control", registry.HostScope}}
	status, body := localSocketPostTo(t, "/api/v1/pairings", invite)
	var asked struct {
		AskID       string `json:"askId"`
		Description string `json:"description"`
	}
	if status != http.StatusAccepted || json.Unmarshal([]byte(body), &asked) != nil || asked.AskID == "" {
		t.Fatalf("an agent's host invite answered %d %s, want an ask", status, body)
	}
	if codes := unusedPairingCodes(t, reg); len(codes) != 0 {
		t.Fatalf("asking made pairing codes %v", codes)
	}
	ask, found, err := reg.Ask(asked.AskID)
	if err != nil || !found || ask.RoutedTo != registry.AskToPerson || ask.SessionID != "claude-one" || !strings.Contains(ask.Title, "pairs another host") {
		t.Fatalf("ask=%+v found=%v err=%v, want one routed to the person naming a host pairing", ask, found, err)
	}

	handler := d.dashboardHandler(&dashboardServer{token: dashboardTestToken, devices: reg})
	if refused := dashboardCall(t, handler, http.MethodPost, "/api/v1/actions", dashboardTestToken, answerBody(ask, registry.ApprovalAllow)); refused.Code != http.StatusForbidden {
		t.Fatalf("the dashboard token allowed the ask: %d %s", refused.Code, refused.Body.String())
	}
	if codes := unusedPairingCodes(t, reg); len(codes) != 0 {
		t.Fatalf("a refused allow made pairing codes %v", codes)
	}

	phone := deviceToken(t, reg, "Phone", "read", "control")
	allowed := dashboardCall(t, handler, http.MethodPost, "/api/v1/actions", phone, answerBody(ask, registry.ApprovalAllow))
	if allowed.Code != http.StatusOK || !strings.Contains(allowed.Body.String(), "agenthail://pair?") {
		t.Fatalf("the person's allow answered %d %s, want the pairing link", allowed.Code, allowed.Body.String())
	}
	if codes := unusedPairingCodes(t, reg); len(codes) != 1 || !strings.Contains(codes[0], registry.HostScope) {
		t.Fatalf("allowing made pairing codes %v, want the one host invite asked for", codes)
	}
	approval, _, err := reg.Approval(ask.ID)
	if err != nil || approval.Status != registry.ApprovalRan || !strings.Contains(approval.Result, "agenthail://pair?") {
		t.Fatalf("approval=%+v err=%v, want it ran with the whole link for the asker", approval, err)
	}
}

func TestThePersonsTerminalPairsOnTheLocalSocketWithoutBeingAsked(t *testing.T) {
	d, reg, _, _ := mcpSocketDaemon(t)
	stop, err := d.StartLocalSocket()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(stop)
	status, body := localSocketPostTo(t, "/api/v1/dashboard/login-links", map[string]bool{"remote": false})
	if status != http.StatusOK || !strings.Contains(body, "login=") {
		t.Fatalf("a login link from outside every session answered %d %s", status, body)
	}
	if asks, err := reg.OpenAsks(); err != nil || len(asks) != 0 {
		t.Fatalf("the person's own terminal raised asks %v (%v)", asks, err)
	}
}

func TestTheDashboardTokenCannotPairOverTheDashboardAPI(t *testing.T) {
	pairingRemoteAccess(t)
	d, reg, _, _, _ := daemonFixture(t)
	handler := d.dashboardHandler(&dashboardServer{token: dashboardTestToken, devices: reg})
	invite := `{"name":"Agenthail host","scopes":["read","control","host"]}`
	for _, change := range []struct{ method, path, body string }{
		{http.MethodPost, "/api/v1/pairings", invite},
		{http.MethodPost, "/api/v1/dashboard/login-links", `{}`},
		{http.MethodPut, "/api/v1/host", `{"name":"elsewhere"}`},
		{http.MethodPost, "/api/v1/host/signing-key", `{"revoke":true}`},
	} {
		if response := dashboardCall(t, handler, change.method, change.path, dashboardTestToken, change.body); response.Code != http.StatusForbidden {
			t.Fatalf("%s %s with the dashboard token answered %d %s", change.method, change.path, response.Code, response.Body.String())
		}
	}
	if codes := unusedPairingCodes(t, reg); len(codes) != 0 {
		t.Fatalf("refused calls made pairing codes %v", codes)
	}
	if identity, err := reg.HostIdentity(); err != nil || identity.Name == "elsewhere" {
		t.Fatalf("a refused rename changed the host: %+v %v", identity, err)
	}
	laptop := deviceToken(t, reg, "Laptop", "read", "control", "settings")
	if response := dashboardCall(t, handler, http.MethodPost, "/api/v1/pairings", laptop, invite); response.Code != http.StatusCreated {
		t.Fatalf("a paired device's invite answered %d %s", response.Code, response.Body.String())
	}
}

func TestAnInviteFromASessionAgenthailHasNotRecordedIsRefusedWithoutAnAsk(t *testing.T) {
	d, reg, root, _ := mcpSocketDaemon(t)
	wait := mcpSocketSessionWait
	mcpSocketSessionWait = 200 * time.Millisecond
	t.Cleanup(func() { mcpSocketSessionWait = wait })
	stop, err := d.StartLocalSocket()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(stop)
	agent := &relayedSession{record: filepath.Join(root, "sessions", strconv.Itoa(os.Getppid())+".json")}
	agent.writeFor(t, os.Getppid(), "claude-unrecorded", true)

	status, body := localSocketPostTo(t, "/api/v1/pairings", map[string]any{"name": "Agenthail host", "scopes": []string{"read", "control", registry.HostScope}})
	if status != http.StatusServiceUnavailable || !strings.Contains(body, "session_unknown") {
		t.Fatalf("an invite from an unrecorded session answered %d %s", status, body)
	}
	if asks, err := reg.OpenAsks(); err != nil || len(asks) != 0 {
		t.Fatalf("an unrecorded session raised asks %v (%v)", asks, err)
	}
	if codes := unusedPairingCodes(t, reg); len(codes) != 0 {
		t.Fatalf("a refused invite made pairing codes %v", codes)
	}
}
