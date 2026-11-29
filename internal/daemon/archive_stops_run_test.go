package daemon

import (
	"errors"
	"net/http"
	"slices"
	"strings"
	"testing"

	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/hosts"
)

func TestALeadArchivingItsWorkerOnAPairedHostStopsTheWorkersRun(t *testing.T) {
	h := newHostTargets(t, true)
	out, refused := callMCP(t, h.caller, "agenthail_archive", map[string]any{"target": "vps::@builder", "clientRequestId": "archive-builder"})
	if refused {
		t.Fatalf("archive refused: %v", out)
	}
	if got := h.remote.fake.stoppedRuns(); !slices.Equal(got, []string{"remote-c"}) {
		t.Fatalf("stopped runs on the paired host = %v, want remote-c's", got)
	}
	if archived, err := h.remote.reg.SessionArchived("remote-c"); err != nil || !archived {
		t.Fatalf("archived=%v err=%v on the owning host", archived, err)
	}
}

func TestAnArchiveWhoseRunCannotBeStoppedIsRefusedAndLeavesTheSessionUnarchived(t *testing.T) {
	h := newHostTargets(t, true)
	h.remote.fake.mu.Lock()
	h.remote.fake.stopErr = errors.New("the Claude host is not answering")
	h.remote.fake.mu.Unlock()
	out, refused := callMCP(t, h.caller, "agenthail_archive", map[string]any{"target": "vps::@builder", "clientRequestId": "archive-builder"})
	if !refused || !strings.Contains(out["message"].(string), "could not be stopped") {
		t.Fatalf("refused=%v out=%v, want the archive refused because the run could not be stopped", refused, out)
	}
	if archived, err := h.remote.reg.SessionArchived("remote-c"); err != nil || archived {
		t.Fatalf("archived=%v err=%v, want the session left unarchived", archived, err)
	}
}

func TestALeadUnarchivesItsWorkerOnAPairedHostWhileEveryOtherActionStaysRefused(t *testing.T) {
	h := newHostTargets(t, true)
	if out, refused := callMCP(t, h.caller, "agenthail_archive", map[string]any{"target": "vps::@builder", "clientRequestId": "archive"}); refused {
		t.Fatalf("archive refused: %v", out)
	}
	for _, tool := range []struct {
		name string
		args map[string]any
	}{
		{"agenthail_steer", map[string]any{"target": "vps::@builder", "message": "steer while archived"}},
		{"agenthail_interrupt", map[string]any{"target": "vps::@builder"}},
		{"agenthail_send", map[string]any{"target": "vps::@builder", "message": "now while archived", "mode": "now"}},
		{"agenthail_alias", map[string]any{"target": "vps::@builder", "name": "renamed"}},
	} {
		tool.args["clientRequestId"] = "archived-" + tool.name
		out, refused := callMCP(t, h.caller, tool.name, tool.args)
		refusedFor(t, out, refused, "out_of_scope", "archived")
	}
	target := hosts.Qualify(h.record.ID, "remote-c")
	cli := func(action string) scopeAnswer {
		return askScope(t, h.local.daemon, daemonapi.ScopeRequest{SessionID: "local-a", Action: "control", Payload: scopePayload(daemonapi.PersonActionAPI, `{"action":"`+action+`","sessionId":"`+target+`"}`)}, "127.0.0.1:50000")
	}
	if refused := cli("interrupt"); refused.status != http.StatusForbidden || refused.rule != "archived" {
		t.Fatalf("the CLI's interrupt of an archived session: %d %s", refused.status, refused.body)
	}
	if admitted := cli("session-unarchive"); admitted.status != http.StatusOK || admitted.reply.TargetID != target {
		t.Fatalf("the CLI's unarchive of an archived session: %d %s", admitted.status, admitted.body)
	}
	if out, refused := callMCP(t, h.caller, "agenthail_archive", map[string]any{"target": "vps::@builder", "restore": true, "clientRequestId": "restore"}); refused {
		t.Fatalf("restore refused: %v", out)
	}
	if archived, err := h.remote.reg.SessionArchived("remote-c"); err != nil || archived {
		t.Fatalf("archived=%v err=%v on the owning host after the restore", archived, err)
	}
}
