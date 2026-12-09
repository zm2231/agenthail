package daemon

import (
	"context"
	"encoding/json"
	"net/http"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/agentroles"
	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/testkit"
)

func TestAnAgentReachesAnotherProjectsSessionOnAPairedHostAsItsRoleDecides(t *testing.T) {
	h := newHostTargets(t, false)
	here, there := &toldPerson{}, &toldPerson{}
	h.local.daemon.notifyDesktop, h.remote.daemon.notifyDesktop = here.notify, there.notify

	if out, refused := h.send(t, "vps::remote-b", "allowed across", nil); refused || !h.reached("allowed across") {
		t.Fatalf("a message to another project's session under allow: refused=%v out=%v", refused, out)
	}
	if told := here.told(); len(told) != 0 {
		t.Fatalf("the person was told %q of a message the role allows", told)
	}

	out, refused := callMCP(t, h.caller, "agenthail_steer", map[string]any{"target": "vps::remote-b", "message": "steered across", "clientRequestId": "steer-across"})
	if refused || !h.reached("steered across") {
		t.Fatalf("a steer under notify: refused=%v out=%v", refused, out)
	}
	if told := here.told(); len(told) != 1 || !strings.Contains(told[0], "Steered") || !strings.Contains(told[0], "on vps") {
		t.Fatalf("the person was told %q, want the steer once", told)
	}

	setRoleDecision(t, h.local.reg, agentroles.Worker, crossProjectMessage, agentroles.Notify)
	if out, refused := h.send(t, "vps::remote-b", "told across", nil); refused || !h.reached("told across") {
		t.Fatalf("a message under notify: refused=%v out=%v", refused, out)
	}
	if told := here.told(); len(told) != 2 || !strings.Contains(told[1], "a message") {
		t.Fatalf("the person was told %q, want the message as the second notice", told)
	}
	if told := there.told(); len(told) != 0 {
		t.Fatalf("the owning host told the person %q; the caller's host tells them", told)
	}

	out, refused = callMCP(t, h.caller, "agenthail_alias", map[string]any{"target": "vps::remote-b", "name": "renamed", "clientRequestId": "alias-across"})
	refusedFor(t, out, refused, "out_of_scope", "not_queued")

	if err := h.remote.reg.ArchiveSession("remote-b", time.Now()); err != nil {
		t.Fatal(err)
	}
	out, refused = h.send(t, "vps::remote-b", "to the archived", nil)
	refusedFor(t, out, refused, "out_of_scope", "archived")
	if h.reached("to the archived") {
		t.Fatal("a message to an archived session on the paired host was delivered")
	}
}

func TestAMessageToANoProjectSessionOnAPairedHostIsAskedOnTheSendersHostOnce(t *testing.T) {
	h := newHostTargets(t, false)
	moveSession(t, h.remote, "remote-loose", t.TempDir(), time.Now())
	if project := h.remote.daemon.resolveProject(h.remote.fake.sessions["remote-loose"]); project != "" {
		t.Fatalf("the loose session resolved to project %q", project)
	}
	target := hosts.Qualify(h.record.ID, "remote-loose")

	if out, refused := h.send(t, target, "to no project", nil); refused || !h.reached("to no project") {
		t.Fatalf("a message to a no-project session under allow: refused=%v out=%v", refused, out)
	}

	crossProjectAsks(t, h.local.reg)
	out, refused := h.send(t, target, "needs the person", nil)
	refusedFor(t, out, refused, "out_of_scope", "different_project")
	if detail, _ := out["detail"].(map[string]any); detail["approvable"] != true {
		t.Fatalf("the refusal %v is not one the person can allow", out)
	}
	out, refused = h.send(t, target, "needs the person", map[string]any{"askPerson": true, "reason": "it asked for the build log"})
	askID, _ := out["requestId"].(string)
	if refused || askID == "" {
		t.Fatalf("asking the person: refused=%v out=%v", refused, out)
	}
	if asks, err := h.remote.reg.OpenAsks(); err != nil || len(asks) != 0 {
		t.Fatalf("the owning host raised %+v (%v); only the sender's host asks", asks, err)
	}
	body, _ := json.Marshal(map[string]any{"action": "respond", "sessionId": "local-a", "requestId": askID, "decision": map[string]any{"choices": []string{registry.ApprovalAllow}}})
	if reply := h.local.daemon.performAction(context.Background(), thePerson, actionFormatAPIv1, body, ""); reply.Status != http.StatusOK {
		t.Fatalf("allowing it answered %d %s", reply.Status, reply.Body)
	}
	testkit.Eventually(t, "the allowed message delivered", 10*time.Second, func() bool { return h.reached("needs the person") })
}

func TestTheOwningHostAppliesAForwardedCrossProjectDecisionToItsOwnAction(t *testing.T) {
	h := newHostTargets(t, false)
	forward := func(action string, fields map[string]any) (int, string) {
		t.Helper()
		body := map[string]any{"action": action, "sessionId": hosts.Qualify(h.record.ID, "remote-b"), "message": "forwarded " + action, "sourceSessionId": "local-a", "scopeProjectId": widgetProject}
		for key, value := range fields {
			body[key] = value
		}
		response := h.local.request(t, http.MethodPost, "/api/v1/actions", body)
		var reply struct {
			ControlDecision string `json:"controlDecision"`
			Detail          struct {
				Rule string `json:"rule"`
			} `json:"detail"`
		}
		_ = json.Unmarshal(response.Body.Bytes(), &reply)
		if response.Code != http.StatusOK {
			return response.Code, reply.Detail.Rule
		}
		return response.Code, reply.ControlDecision
	}
	for _, c := range []struct {
		name, action string
		fields       map[string]any
		status       int
		want         string
	}{
		{"a send with no cross-project decision", "send", nil, http.StatusForbidden, "different_project"},
		{"a send with an ask forwarded", "send", map[string]any{"scopeCrossSend": agentroles.Ask}, http.StatusForbidden, "different_project"},
		{"a steer carrying only the message decision", "steer", map[string]any{"scopeCrossSend": agentroles.Allow, "scopeRank": "full"}, http.StatusForbidden, "different_project"},
		{"an alias carrying both decisions", "alias", map[string]any{"alias": "taken", "scopeCrossSend": agentroles.Allow, "scopeCrossSteer": agentroles.Allow, "scopeRank": "full"}, http.StatusForbidden, "different_project"},
		{"a steer above the caller's ceiling", "steer", map[string]any{"scopeCrossSteer": agentroles.Allow, "scopeRank": "edits"}, http.StatusForbidden, "exceeds_ceiling"},
		{"a send the role allows", "send", map[string]any{"scopeCrossSend": agentroles.Allow}, http.StatusOK, agentroles.Allow},
		{"a steer the role notifies of", "steer", map[string]any{"scopeCrossSteer": agentroles.Notify}, http.StatusOK, agentroles.Notify},
	} {
		if status, got := forward(c.action, c.fields); status != c.status || got != c.want {
			t.Fatalf("%s: status=%d got %q, want %d %q", c.name, status, got, c.status, c.want)
		}
	}
	if named, err := h.remote.reg.LookupAlias("taken"); err == nil && named != "" {
		t.Fatalf("a refused alias reached the paired host: %q", named)
	}
}

func TestTheOwningHostDecidesASendFromACallerInNoProject(t *testing.T) {
	h := newHostTargets(t, false)
	here := &toldPerson{}
	h.local.daemon.notifyDesktop = here.notify
	moveSession(t, h.local, "local-b", t.TempDir(), time.Now())
	h.local.daemon.discoverCatalog(context.Background())
	loose := mustMCP(t, h.local, "local-b")
	setRoleDecision(t, h.local.reg, agentroles.Worker, crossProjectMessage, agentroles.Notify)

	if out, refused := callMCP(t, loose, "agenthail_send", map[string]any{"target": "vps::remote-b", "message": "from no project", "clientRequestId": "loose-1"}); refused || !h.reached("from no project") {
		t.Fatalf("a send from a caller in no project under notify: refused=%v out=%v", refused, out)
	}
	if told := here.told(); len(told) != 1 || !strings.Contains(told[0], "a message") {
		t.Fatalf("the person was told %q, want the message once", told)
	}

	h.goAway(t)
	out, refused := callMCP(t, loose, "agenthail_send", map[string]any{"target": "vps::remote-b", "message": "queued from no project", "clientRequestId": "loose-2"})
	queuedReceipt(t, out, refused)
	if err := h.remote.reg.ArchiveSession("remote-b", time.Now()); err != nil {
		t.Fatal(err)
	}
	h.comeBack(t)
	testkit.Eventually(t, "the queued send settled", 15*time.Second, func() bool {
		queued, err := h.local.reg.HostDeliveries(h.record.ID)
		return err == nil && len(queued) == 0
	})
	if h.reached("queued from no project") {
		t.Fatal("the owning host delivered a queued send to a session archived before it arrived")
	}
}
