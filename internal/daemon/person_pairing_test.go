package daemon

import (
	"context"
	"encoding/json"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/daemonctl"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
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

func localSocketGet(t *testing.T, target string) (int, string) {
	t.Helper()
	client := &http.Client{Transport: &http.Transport{DialContext: func(ctx context.Context, _, _ string) (net.Conn, error) {
		return (&net.Dialer{}).DialContext(ctx, "unix", daemonctl.LocalSocketPath())
	}}}
	response, err := client.Get("http://agenthail" + target)
	if err != nil {
		t.Fatal(err)
	}
	defer response.Body.Close()
	body, _ := io.ReadAll(response.Body)
	return response.StatusCode, string(body)
}

type claimedAsk struct {
	AskID       string `json:"askId"`
	Description string `json:"description"`
	Code        string `json:"code"`
	Claim       string `json:"claim"`
}

func approvalFor(t *testing.T, id, claim string) (int, string) {
	t.Helper()
	return localSocketGet(t, "/api/v1/approvals?"+url.Values{"id": {id}, "claim": {claim}}.Encode())
}

func TestTheFirstDeviceOnAnUnpairedHostIsPairedOnceAndThePersonIsTold(t *testing.T) {
	d, _, _, _ := mcpSocketDaemon(t)
	var notices []string
	d.notifyDesktop = func(title, _, _, _, _ string, _ []surface.RequestAction) error {
		notices = append(notices, title)
		return nil
	}
	stop, err := d.StartLocalSocket()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(stop)
	status, body := localSocketPostTo(t, "/api/v1/dashboard/login-links", map[string]bool{"remote": false})
	if status != http.StatusOK || !strings.Contains(body, "login=") {
		t.Fatalf("the first login link on a host with nothing paired answered %d %s", status, body)
	}
	if !slices.Contains(notices, "First device paired directly") {
		t.Fatalf("notices %v, want the person told the first device was paired without asking", notices)
	}
	var asked claimedAsk
	status, body = localSocketPostTo(t, "/api/v1/dashboard/login-links", map[string]bool{"remote": false})
	if status != http.StatusAccepted || json.Unmarshal([]byte(body), &asked) != nil || asked.Claim == "" {
		t.Fatalf("a second login link answered %d %s, want an ask: the first-device slot is used once", status, body)
	}
}

func TestAHostPairedWithAnotherHostHasNoFirstDeviceToGive(t *testing.T) {
	d, reg, _, _ := mcpSocketDaemon(t)
	if _, err := reg.AddHost(registry.PairedHost{ID: "h0123456789ab", Name: "vps", Endpoint: "https://vps.example.ts.net:7412", Address: "100.64.0.2", Token: "ahd_synthetic"}); err != nil {
		t.Fatal(err)
	}
	stop, err := d.StartLocalSocket()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(stop)
	var asked claimedAsk
	status, body := localSocketPostTo(t, "/api/v1/dashboard/login-links", map[string]bool{"remote": false})
	if status != http.StatusAccepted || json.Unmarshal([]byte(body), &asked) != nil || asked.Claim == "" {
		t.Fatalf("a login link on a host paired with another answered %d %s, want an ask: the person answers there", status, body)
	}
}

func TestAnAgentOnAnUnpairedHostDoesNotTakeTheFirstDeviceSlot(t *testing.T) {
	d, reg, root, _ := mcpSocketDaemon(t)
	stop, err := d.StartLocalSocket()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(stop)
	registerClaude(t, reg, "claude-one")
	agent := &relayedSession{record: filepath.Join(root, "sessions", strconv.Itoa(os.Getppid())+".json")}
	agent.writeFor(t, os.Getppid(), "claude-one", true)
	status, body := localSocketPostTo(t, "/api/v1/dashboard/login-links", map[string]bool{"remote": false})
	if status != http.StatusAccepted || strings.Contains(body, "login=") || strings.Contains(body, "claim") {
		t.Fatalf("an agent's login link on a host with nothing paired answered %d %s, want an ask its session hears", status, body)
	}
}

func TestACommandOutsideEverySessionAsksAndOnlyItsClaimReadsTheLink(t *testing.T) {
	d, reg, _, _ := mcpSocketDaemon(t)
	remoteAccessOn(t)
	phone := deviceToken(t, reg, "Phone", "read", "control")
	stop, err := d.StartLocalSocket()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(stop)
	invite := map[string]any{"name": "Agenthail host", "scopes": []string{"read", "control", registry.HostScope}}
	before, err := d.ownDecisionsRevision(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	var asked, again claimedAsk
	status, body := localSocketPostTo(t, "/api/v1/pairings", invite)
	if status != http.StatusAccepted || json.Unmarshal([]byte(body), &asked) != nil || asked.Claim == "" || len(asked.Code) != 4 {
		t.Fatalf("a host invite from a command with no agent above it answered %d %s, want an ask with a code and claim", status, body)
	}
	if !strings.Contains(asked.Description, "outside every agent session") || !strings.HasPrefix(asked.Description, "Code "+asked.Code+": ") {
		t.Fatalf("the ask reads %q, want it to lead with its code, which every surface's clipped title keeps, and say where it came from", asked.Description)
	}
	if codes := unusedPairingCodes(t, reg); len(codes) != 0 {
		t.Fatalf("asking made pairing codes %v", codes)
	}
	if after, err := d.ownDecisionsRevision(context.Background()); err != nil || after == before {
		t.Fatalf("the decisions revision stayed %s (%v) after the ask, so no app would read it", after, err)
	}
	status, body = localSocketPostTo(t, "/api/v1/pairings", invite)
	if status != http.StatusAccepted || json.Unmarshal([]byte(body), &again) != nil || again.AskID == asked.AskID {
		t.Fatalf("the same invite again answered %d %s, want its own ask: a second caller must not share the first's", status, body)
	}
	if status, body := approvalFor(t, asked.AskID, again.Claim); status != http.StatusNotFound {
		t.Fatalf("another ask's claim read this one: %d %s", status, body)
	}
	if status, body := approvalFor(t, asked.AskID, asked.Claim); status != http.StatusOK || !strings.Contains(body, `"pending"`) {
		t.Fatalf("the waiting caller read %d %s, want pending", status, body)
	}
	ask, found, err := reg.Ask(asked.AskID)
	if err != nil || !found || ask.RoutedTo != registry.AskToPerson {
		t.Fatalf("ask=%+v found=%v err=%v, want it routed to the person", ask, found, err)
	}
	handler := d.dashboardHandler(&dashboardServer{token: dashboardTestToken, devices: reg})
	listed := dashboardCall(t, handler, http.MethodGet, "/api/v1/decisions", phone, "")
	var page struct {
		Decisions []struct {
			Key         string `json:"key"`
			SessionID   string `json:"sessionId"`
			SessionName string `json:"sessionName"`
			Reason      string `json:"reason"`
			Answerable  bool   `json:"answerable"`
			Requests    []struct {
				ID        string `json:"id"`
				Questions []struct {
					Options []struct {
						ID string `json:"id"`
					} `json:"options"`
				} `json:"questions"`
			} `json:"requests"`
		} `json:"decisions"`
	}
	if listed.Code != http.StatusOK || json.Unmarshal(listed.Body.Bytes(), &page) != nil {
		t.Fatalf("the phone's decisions answered %d %s", listed.Code, listed.Body.String())
	}
	var shown []string
	for _, decision := range page.Decisions {
		if decision.SessionID != surface.PersonSessionID {
			continue
		}
		if host := d.hostIdentity().ID; host == "" || !strings.Contains(decision.Key, host) {
			t.Fatalf("the asks from outside every session are keyed %q, which every computer would share: apps that merge computers' decisions would hide one", decision.Key)
		}
		if !decision.Answerable || decision.SessionName != outsideEverySession || !strings.HasPrefix(decision.Reason, "Code "+asked.Code+": ") {
			t.Fatalf("the asks from outside every session are listed as %s, want one answerable decision named for where they came from, leading with the oldest ask's code", listed.Body.String())
		}
		for _, request := range decision.Requests {
			options := []string{}
			for _, question := range request.Questions {
				for _, option := range question.Options {
					options = append(options, option.ID)
				}
			}
			if slices.Equal(options, []string{registry.ApprovalAllow, registry.ApprovalDeny}) {
				shown = append(shown, request.ID)
			}
		}
	}
	if !slices.Equal(shown, []string{asked.AskID, again.AskID}) {
		t.Fatalf("the phone's decisions list %v, want one decision holding both asks %s and %s, each with Allow and Deny: %s", shown, asked.AskID, again.AskID, listed.Body.String())
	}
	if refused := dashboardCall(t, handler, http.MethodPost, "/api/v1/actions", dashboardTestToken, answerBody(ask, registry.ApprovalAllow)); refused.Code != http.StatusForbidden {
		t.Fatalf("the dashboard token allowed the ask: %d %s", refused.Code, refused.Body.String())
	}
	if allowed := dashboardCall(t, handler, http.MethodPost, "/api/v1/actions", phone, answerBody(ask, registry.ApprovalAllow)); allowed.Code != http.StatusOK {
		t.Fatalf("the person's allow answered %d %s", allowed.Code, allowed.Body.String())
	}
	if status, body := approvalFor(t, asked.AskID, asked.Claim); status != http.StatusOK || !strings.Contains(body, `"ran"`) || !strings.Contains(body, "agenthail://pair?") {
		t.Fatalf("the waiting caller read %d %s, want the link it was allowed", status, body)
	}
	if status, body := approvalFor(t, asked.AskID, again.Claim); status != http.StatusNotFound {
		t.Fatalf("another ask's claim read the link: %d %s", status, body)
	}
}

func TestTheSignedAppPairsAndAnswersAsThePerson(t *testing.T) {
	d, reg, root, _ := mcpSocketDaemon(t)
	remoteAccessOn(t)
	deviceToken(t, reg, "Phone", "read", "control")
	app := signedApp(d)
	stop, err := d.StartLocalSocket()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(stop)
	app.Store(true)
	if status, body := localSocketPostTo(t, "/api/v1/dashboard/login-links", map[string]bool{"remote": false}); status != http.StatusOK || !strings.Contains(body, "login=") {
		t.Fatalf("the app's login link answered %d %s", status, body)
	}
	app.Store(false)
	registerClaude(t, reg, "claude-one")
	agent := &relayedSession{record: filepath.Join(root, "sessions", strconv.Itoa(os.Getppid())+".json")}
	agent.writeFor(t, os.Getppid(), "claude-one", true)
	var asked claimedAsk
	status, body := localSocketPostTo(t, "/api/v1/pairings", map[string]any{"name": "Agenthail host", "scopes": []string{"read", "control", registry.HostScope}})
	if status != http.StatusAccepted || json.Unmarshal([]byte(body), &asked) != nil {
		t.Fatalf("an agent's invite answered %d %s", status, body)
	}
	ask, _, err := reg.Ask(asked.AskID)
	if err != nil {
		t.Fatal(err)
	}
	var answer map[string]any
	if err := json.Unmarshal([]byte(answerBody(ask, registry.ApprovalAllow)), &answer); err != nil {
		t.Fatal(err)
	}
	if err := os.Remove(agent.record); err != nil {
		t.Fatal(err)
	}
	if status, body := localSocketPostTo(t, "/api/v1/actions", answer); status != http.StatusForbidden || !strings.Contains(body, answerWrite.rule) {
		t.Fatalf("a command outside every session answered for the person: %d %s", status, body)
	}
	if status, body := localSocketPostTo(t, "/api/v1/asks", map[string]any{"op": "answer", "askId": ask.ID}); status != http.StatusForbidden || !strings.Contains(body, answerWrite.rule) {
		t.Fatalf("a command outside every session answered an ask for the person: %d %s", status, body)
	}
	app.Store(true)
	if status, body := localSocketPostTo(t, "/api/v1/actions", answer); status != http.StatusOK || !strings.Contains(body, "agenthail://pair?") {
		t.Fatalf("the app's allow answered %d %s", status, body)
	}
	if answered, _, err := reg.Ask(ask.ID); err != nil || answered.AnsweredVia != personAppActor {
		t.Fatalf("the ask was answered via %q (%v), want the app named", answered.AnsweredVia, err)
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
