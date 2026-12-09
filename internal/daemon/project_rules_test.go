package daemon

import (
	"context"
	"encoding/json"
	"net/http"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/broadcast"
	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/testkit"
)

func rulesAt(t *testing.T, reg *registry.Registry, project string) registry.ProjectSetting {
	t.Helper()
	setting, _, err := reg.ProjectSettingRecord(project, registry.ProjectSettingRules)
	if err != nil {
		t.Fatal(err)
	}
	return setting
}

func setRulesBody(project, text string) string {
	body, _ := json.Marshal(map[string]string{"action": "project-setting", "projectId": project, "setting": registry.ProjectSettingRules, "value": text})
	return string(body)
}

func TestAProjectsRulesAreSetByThePersonOrItsOwnLeadAndSayWhichOne(t *testing.T) {
	f := newApprovalFixture(t)
	project, err := broadcast.FindProject(f.r, "widget")
	if err != nil {
		t.Fatal(err)
	}
	other := "implicit:" + t.TempDir()
	for _, c := range []struct {
		name   string
		caller string
		body   string
		status int
	}{
		{"the lead sets its project's rules", f.lead.ID, setRulesBody(project.ID, "One ticket."), http.StatusOK},
		{"a worker sets its project's rules", f.worker.ID, setRulesBody(project.ID, "One ticket."), http.StatusForbidden},
		{"the lead sets another project's rules", f.lead.ID, setRulesBody(other, "One ticket."), http.StatusForbidden},
	} {
		answer := askScope(t, f.d, daemonapi.ScopeRequest{SessionID: c.caller, Action: "operator", Payload: scopePayload(daemonapi.PersonActionAPI, c.body)}, "127.0.0.1:50000")
		if answer.status != c.status {
			t.Errorf("%s: %d %s, want %d", c.name, answer.status, answer.body, c.status)
		}
	}

	ctx := context.Background()
	if reply := f.d.performAction(ctx, sessionPrincipal(f.lead.ID), actionFormatAPIv1, []byte(setRulesBody(project.ID, "  One ticket.\n")), ""); reply.Status != http.StatusOK {
		t.Fatalf("the lead's set answered %d %s", reply.Status, reply.Body)
	}
	if got := rulesAt(t, f.r, project.ID); got.Value != "One ticket." || got.ChangedBy != "the project's lead, @widget-lead" {
		t.Fatalf("the lead's rules are %+v, want the trimmed text set by the project's lead", got)
	}
	if reply := f.d.performAction(ctx, thePerson, actionFormatAPIv1, []byte(setRulesBody(project.ID, "No subagents.")), ""); reply.Status != http.StatusOK {
		t.Fatalf("the person's set answered %d %s", reply.Status, reply.Body)
	}
	if got := rulesAt(t, f.r, project.ID); got.Value != "No subagents." || got.ChangedBy != "" {
		t.Fatalf("the person's rules are %+v, want them set by the person", got)
	}
	namingTheLead := func(text string) []byte {
		body, _ := json.Marshal(map[string]string{"action": "project-setting", "projectId": project.ID, "setting": registry.ProjectSettingRules, "value": text, "sourceSessionId": f.lead.ID})
		return body
	}
	if reply := f.d.performAction(ctx, thePerson, actionFormatAPIv1, namingTheLead("Forge only."), ""); reply.Status != http.StatusOK {
		t.Fatalf("the person's set naming the lead answered %d %s", reply.Status, reply.Body)
	}
	if got := rulesAt(t, f.r, project.ID); got.ChangedBy != "" {
		t.Fatalf("the person's set that names the lead as its source is recorded as set by %q, want the person", got.ChangedBy)
	}
	cli := principal{ID: localDashboardPrincipal, Kind: principalPerson, Claimed: daemonapi.CLIActor, DashboardBearer: true}
	if reply := f.d.performAction(ctx, cli, actionFormatAPIv1, namingTheLead("Forge only, from the lead's CLI."), ""); reply.Status != http.StatusOK {
		t.Fatalf("the lead's CLI set answered %d %s", reply.Status, reply.Body)
	}
	if got := rulesAt(t, f.r, project.ID); got.ChangedBy != "the project's lead, @widget-lead" {
		t.Fatalf("the lead's CLI set is recorded as set by %q, want the project's lead", got.ChangedBy)
	}
	if reply := f.d.performAction(ctx, thePerson, actionFormatAPIv1, []byte(setRulesBody(project.ID, strings.Repeat("x", registry.ProjectRulesLimit+1))), ""); reply.Status != http.StatusBadRequest || !strings.Contains(string(reply.Body), "at most 4096 bytes") {
		t.Fatalf("rules over the limit answered %d %s", reply.Status, reply.Body)
	}
	if got := rulesAt(t, f.r, project.ID); got.Value != "Forge only, from the lead's CLI." {
		t.Fatalf("rules over the limit replaced the project's: %q", got.Value)
	}
}

func TestAProjectsRulesAtTheLimitReachAPairedHostWhole(t *testing.T) {
	laptop, server := linkedFederation(t)
	text := strings.Repeat("règle\n", 585) + "x"
	if len(text) != registry.ProjectRulesLimit {
		t.Fatalf("the rules are %d bytes, want the limit", len(text))
	}
	linkAction(t, laptop, map[string]string{"action": "project-setting", "projectId": upstreamProject, "setting": registry.ProjectSettingRules, "value": text})
	testkit.Eventually(t, "the server adopts the laptop's rules", 10*time.Second, func() bool {
		return rulesAt(t, server.reg, upstreamProject).Value == text
	})
	sent := rulesAt(t, laptop.reg, upstreamProject)
	if got := rulesAt(t, server.reg, upstreamProject); got.ChangedBy != sent.ChangedBy || !got.ChangedAt.Equal(sent.ChangedAt) || got.OriginHost != sent.OriginHost {
		t.Fatalf("the server holds rules set by %q at %v on %s, want the laptop's record", got.ChangedBy, got.ChangedAt, got.OriginHost)
	}

	var snapshot struct {
		Projects []dashboardProject        `json:"projects"`
		Settings []registry.ProjectSetting `json:"projectSettings"`
	}
	response := laptop.request(t, http.MethodGet, "/api/v1/snapshot?fresh=1", nil)
	if err := json.Unmarshal(response.Body.Bytes(), &snapshot); err != nil {
		t.Fatalf("%v: %s", err, response.Body)
	}
	var carried []registry.ProjectSetting
	for _, setting := range snapshot.Settings {
		if setting.Name == registry.ProjectSettingRules {
			carried = append(carried, setting)
		}
	}
	if len(carried) != 1 || carried[0].Value != text {
		t.Fatalf("the snapshot a paired host reads carries %d rules, want one with the whole text", len(carried))
	}
	for _, project := range snapshot.Projects {
		if project.ID != upstreamProject {
			continue
		}
		if want := laptop.daemon.localHost().Name; project.Rules == nil || project.Rules.Text != text || project.Rules.Host != want {
			t.Fatalf("the project row carries rules %v, want the whole text set on %s", project.Rules != nil && project.Rules.Text == text, want)
		}
	}
}
