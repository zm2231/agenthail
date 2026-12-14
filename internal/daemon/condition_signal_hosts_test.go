package daemon

import (
	"encoding/json"
	"net/http"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func TestASignalWakesTheSessionsWaitingOnItOnEveryHostOfTheProject(t *testing.T) {
	local, remote, record := widgetOnTwoHosts(t)
	const project = "repo:github.com/example/widget"
	now := time.Now()
	for _, node := range []*federationNode{local, remote} {
		id := map[*federationNode]string{local: "local-a", remote: "remote-a"}[node]
		if err := node.reg.OpenTurn(id, now.Add(-time.Minute)); err != nil {
			t.Fatal(err)
		}
		wait := registry.TurnEnd{SessionID: id, Headline: "Holding", Source: registry.TurnSourceTool, Event: &registry.WaitEvent{Kind: registry.WaitEventCondition, Label: `"forge free"`, Condition: "forge free", Project: project, Deadline: now.Add(time.Hour)}}
		if _, err := node.reg.EndTurn(wait, "", now.Add(-30*time.Second)); err != nil {
			t.Fatal(err)
		}
	}

	response := local.request(t, http.MethodPost, "/api/v1/actions", map[string]any{"action": conditionSignalAction, "condition": "Forge Free", "message": "The ladder replay is done.", "projectId": project, "sourceSessionId": "lead"})
	var answer struct {
		Woken int              `json:"woken"`
		Hosts []channelHostLeg `json:"hosts"`
	}
	if response.Code != http.StatusOK || json.Unmarshal(response.Body.Bytes(), &answer) != nil {
		t.Fatalf("signal status=%d body=%s", response.Code, response.Body)
	}
	if answer.Woken != 2 || len(answer.Hosts) != 1 || answer.Hosts[0].ID != record.ID || answer.Hosts[0].State != channelLegReached {
		t.Fatalf("the signal did not wake a waiter on each host: %s", response.Body)
	}
	for _, node := range []*federationNode{local, remote} {
		rows, err := node.reg.ListQueue(true, nil)
		if err != nil {
			t.Fatal(err)
		}
		woken := 0
		for _, row := range rows {
			if row.SourceSessionID == surface.SystemSessionID && strings.Contains(row.Message, `signaled "forge free"`) && strings.Contains(row.Message, "The ladder replay is done.") {
				woken++
			}
		}
		if woken != 1 {
			t.Fatalf("a host woke %d waiters, want 1: %+v", woken, rows)
		}
	}
}
