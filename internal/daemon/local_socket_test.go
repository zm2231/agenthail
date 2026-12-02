package daemon

import (
	"bytes"
	"context"
	"encoding/json"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"sync/atomic"
	"testing"

	"github.com/zm2231/agenthail/internal/agentroles"
	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/daemonctl"
	"github.com/zm2231/agenthail/internal/peerproc"
	"github.com/zm2231/agenthail/internal/registry"
)

func localSocketPost(t *testing.T, request daemonapi.AgentRoleRequest) (int, string) {
	t.Helper()
	return localSocketPostTo(t, "/api/v1/agents", request)
}

func localSocketPostTo(t *testing.T, path string, request any) (int, string) {
	t.Helper()
	client := &http.Client{Transport: &http.Transport{DialContext: func(ctx context.Context, _, _ string) (net.Conn, error) {
		return (&net.Dialer{}).DialContext(ctx, "unix", daemonctl.LocalSocketPath())
	}}}
	body, _ := json.Marshal(request)
	response, err := client.Post("http://agenthail"+path, "application/json", bytes.NewReader(body))
	if err != nil {
		t.Fatal(err)
	}
	defer response.Body.Close()
	var answer bytes.Buffer
	_, _ = answer.ReadFrom(response.Body)
	return response.StatusCode, answer.String()
}

// signedApp stands in for the code signature check: the app is whichever
// caller connects while it reports true.
func signedApp(d *Daemon) *atomic.Bool {
	app := &atomic.Bool{}
	d.signedApp = func(peerproc.Peer) (bool, error) { return app.Load(), nil }
	return app
}

func TestOnlyTheSignedAppChangesRolesNotATerminalOrAnAgentInASession(t *testing.T) {
	d, reg, root, _ := mcpSocketDaemon(t)
	app := signedApp(d)
	stop, err := d.StartLocalSocket()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(stop)
	registerClaude(t, reg, "claude-one")
	roleOf := func() string {
		t.Helper()
		record, err := reg.Caller("claude-one")
		if err != nil {
			t.Fatal(err)
		}
		return d.callerRole(record, false).Name
	}
	raise := daemonapi.AgentRoleRequest{Op: "assign", Name: agentroles.Operator, Kind: registry.AssignSession, Target: "claude-one"}
	refusals := []daemonapi.AgentRoleRequest{
		raise,
		{Op: "unassign", Kind: registry.AssignSession, Target: "claude-one"},
		{Op: "put", Name: agentroles.Worker, Role: agentroles.Role{Reach: agentroles.ReachAll}},
	}
	for _, request := range refusals {
		if status, body := localSocketPost(t, request); status != http.StatusForbidden || !strings.Contains(body, roleWrite.rule) {
			t.Fatalf("a command outside every session, which an agent can start with no parent left, sent %s and got %d %s", request.Op, status, body)
		}
	}
	app.Store(true)
	if status, body := localSocketPost(t, raise); status != http.StatusOK || roleOf() != agentroles.Operator {
		t.Fatalf("the signed app assigned a role: %d %s, the session holds %s", status, body, roleOf())
	}
	if status, body := localSocketPost(t, daemonapi.AgentRoleRequest{Op: "unassign", Kind: registry.AssignSession, Target: "claude-one"}); status != http.StatusOK {
		t.Fatalf("unassign answered %d %s", status, body)
	}
	app.Store(false)
	agent := &relayedSession{record: filepath.Join(root, "sessions", strconv.Itoa(os.Getppid())+".json")}
	agent.writeFor(t, os.Getppid(), "claude-one", true)
	for _, request := range refusals {
		if status, body := localSocketPost(t, request); status != http.StatusForbidden {
			t.Fatalf("a command inside session claude-one sent %s and got %d %s", request.Op, status, body)
		}
	}
	if role := roleOf(); role != agentroles.Worker {
		t.Fatalf("the session raised itself to %s", role)
	}
	if records, err := reg.AgentRoles(); err != nil || len(records) != 0 {
		t.Fatalf("a refused write left roles %v (%v)", records, err)
	}
}

func TestAnAgentWhoseClaudeRecordIsTornCannotChangeRoles(t *testing.T) {
	d, reg, root, _ := mcpSocketDaemon(t)
	stop, err := d.StartLocalSocket()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(stop)
	registerClaude(t, reg, "claude-one")
	record := filepath.Join(root, "sessions", strconv.Itoa(os.Getppid())+".json")
	if err := os.MkdirAll(filepath.Dir(record), 0700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(record, []byte(`{"pid":`+strconv.Itoa(os.Getppid())+`,"sessionId":"claude-o`), 0600); err != nil {
		t.Fatal(err)
	}
	raise := daemonapi.AgentRoleRequest{Op: "assign", Name: agentroles.Operator, Kind: registry.AssignSession, Target: "claude-one"}
	if status, body := localSocketPost(t, raise); status != http.StatusForbidden {
		t.Fatalf("a command below a Claude process whose record is torn got %d %s", status, body)
	}
	if assignments, err := reg.AgentRoleAssignments(); err != nil || len(assignments) != 0 {
		t.Fatalf("a refused write left assignments %v (%v)", assignments, err)
	}
}

func TestEachRoleCarriesTheDefaultItsReachGivesEveryAction(t *testing.T) {
	d, _, _, _ := mcpSocketDaemon(t)
	signedApp(d).Store(true)
	stop, err := d.StartLocalSocket()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(stop)
	put := daemonapi.AgentRoleRequest{Op: "put", Name: "narrow", Role: agentroles.Role{Reach: agentroles.ReachDescendants, Actions: map[string]string{"project-rename": agentroles.Notify}}}
	status, body := localSocketPost(t, put)
	var view daemonapi.AgentRolesView
	if status != http.StatusOK || json.Unmarshal([]byte(body), &view) != nil {
		t.Fatalf("put answered %d %s", status, body)
	}
	roles := map[string]daemonapi.AgentRoleView{}
	for _, role := range view.Roles {
		roles[role.Name] = role
	}
	narrow, lead := roles["narrow"], roles[agentroles.Lead]
	if narrow.EffectiveDefaults["project-rename"] != agentroles.Ask || narrow.Decisions["project-rename"] != agentroles.Notify {
		t.Fatalf("a role without project reach: default %q, decision %q", narrow.EffectiveDefaults["project-rename"], narrow.Decisions["project-rename"])
	}
	if lead.EffectiveDefaults["project-rename"] != agentroles.Allow || narrow.EffectiveDefaults["session-create-remote"] != agentroles.Notify {
		t.Fatalf("lead default %q, narrow remote-start default %q", lead.EffectiveDefaults["project-rename"], narrow.EffectiveDefaults["session-create-remote"])
	}
	for _, role := range view.Roles {
		for _, action := range agentroles.Actions {
			if _, set := role.Definition.Actions[action.Name]; !set && role.EffectiveDefaults[action.Name] != role.Decisions[action.Name] {
				t.Fatalf("%s %s: the default shown is %q but an agent gets %q", role.Name, action.Name, role.EffectiveDefaults[action.Name], role.Decisions[action.Name])
			}
		}
	}
}

func TestOnlyTheSignedAppChangesAnIdentitysSendMode(t *testing.T) {
	d, reg, root, _ := mcpSocketDaemon(t)
	app := signedApp(d)
	stop, err := d.StartLocalSocket()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(stop)
	registerClaude(t, reg, "claude-one")
	scout, err := reg.AddAgentIdentity("scout")
	if err != nil {
		t.Fatal(err)
	}
	mode := func() string {
		t.Helper()
		mode, err := reg.IdentitySendMode(scout.SessionID)
		if err != nil {
			t.Fatal(err)
		}
		return mode
	}
	now := daemonapi.IdentitySettingsRequest{Identity: "scout", SendMode: registry.SendModeNow}
	if status, body := localSocketPostTo(t, daemonapi.IdentitySettingsPath, now); status != http.StatusForbidden || !strings.Contains(body, settingsWrite.rule) || mode() == registry.SendModeNow {
		t.Fatalf("a command outside every session set scout to send now: %d %s, mode=%s", status, body, mode())
	}
	app.Store(true)
	if status, body := localSocketPostTo(t, daemonapi.IdentitySettingsPath, now); status != http.StatusOK || mode() != registry.SendModeNow {
		t.Fatalf("the signed app set scout to send now: %d %s, mode=%s", status, body, mode())
	}
	app.Store(false)
	agent := &relayedSession{record: filepath.Join(root, "sessions", strconv.Itoa(os.Getppid())+".json")}
	agent.writeFor(t, os.Getppid(), "claude-one", true)
	if status, body := localSocketPostTo(t, daemonapi.IdentitySettingsPath, daemonapi.IdentitySettingsRequest{Identity: "scout", SendMode: registry.SendModeQueue}); status != http.StatusForbidden || mode() != registry.SendModeNow {
		t.Fatalf("a command inside session claude-one changed scout's send mode: %d %s, mode=%s", status, body, mode())
	}
}
