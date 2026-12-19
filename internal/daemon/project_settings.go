package daemon

import (
	"context"
	"fmt"
	"net/http"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/projectresolve"
	"github.com/zm2231/agenthail/internal/registry"
)

func (d *Daemon) doProjectSetting(ctx context.Context, p principal, request projectRequest) (actionResult, error) {
	if request.ProjectID == "" {
		return actionResult{}, invalidRequest("projectId is required")
	}
	if !registry.SharedProjectID(request.ProjectID) && strings.Contains(request.ProjectID, hosts.Separator) {
		return actionResult{}, invalidRequest("a folder of another host can only be set on that host")
	}
	links, records, err := d.projectLinkState()
	if err != nil {
		return actionResult{}, actionFailed(http.StatusInternalServerError, "registry_error", err.Error())
	}
	if link, found := links[request.ProjectID]; found && link.Linked {
		return actionResult{}, actionFailed(http.StatusConflict, "project_linked", fmt.Sprintf("%s is linked into %s, whose settings it follows; set it there", projectresolve.ProjectIDName(link.Joined, records), projectresolve.ProjectIDName(link.Survivor, records)))
	}
	value, changedBy := request.Value, ""
	switch request.Setting {
	case registry.ProjectSettingRules:
		value = strings.TrimSpace(value)
		changedBy = d.rulesSetter(p, request)
	case registry.ProjectSettingAccounts:
		if value, err = d.projectAccountsValue(ctx, request); err != nil {
			return actionResult{}, err
		}
	}
	setting, err := d.Registry.SetProjectSetting(request.ProjectID, request.Setting, value, changedBy)
	if err != nil {
		return actionResult{}, invalidRequest(err.Error())
	}
	d.projectSettingsChanged()
	return actionOK(map[string]any{"ok": true, "setting": map[string]any{"project": setting.Project, "name": setting.Name, "value": setting.Value}}), nil
}

// rulesSetter words who sets a project's rules for the sessions given them,
// on every host: empty for the person, the lead by its name, or the session
// the person allowed to set them. The calling session is the MCP caller, or
// the one the local CLI names; any other front end acts for the person.
func (d *Daemon) rulesSetter(p principal, request projectRequest) string {
	sessionID := ""
	switch {
	case p.Kind == principalSession:
		sessionID = p.Claimed
	case p.Kind == principalPerson && p.Claimed == daemonapi.CLIActor && p.DashboardBearer:
		sessionID = strings.TrimSpace(request.SourceSessionID)
	}
	if sessionID == "" {
		return ""
	}
	if spec, leads, err := d.Registry.CoordinatorOfSession(sessionID); err == nil && leads {
		lead, err := d.catalogProjectOf(spec.ProjectID)
		target, targetErr := d.catalogProjectOf(request.ProjectID)
		if err == nil && targetErr == nil && lead != nil && target != nil && lead.ID == target.ID {
			return "the project's lead, @" + spec.Name
		}
	}
	return d.rowNameOr(sessionID, "session "+sessionID)
}

func (d *Daemon) projectToolsOff(project *projectresolve.CatalogProject) bool {
	if project == nil {
		return false
	}
	value, err := d.Registry.CallerProjectSetting(project.ID, registry.ProjectSettingMCP)
	if err != nil {
		d.log.Printf("MCP socket: reading the tools setting of %s failed: %s", project.DisplayName, err)
		return true
	}
	return value == registry.ProjectMCPOff
}

func (d *Daemon) projectSettingsChanged() {
	d.flushCatalog("project settings")
	d.publishCatalogPresence()
}

func (d *Daemon) adoptProjectSettings(settings []registry.ProjectSetting) error {
	changed, err := d.Registry.AdoptProjectSettings(settings)
	if err != nil || !changed {
		return err
	}
	d.projectSettingsChanged()
	return nil
}

func sharedProjectSettings(settings []registry.ProjectSetting) []registry.ProjectSetting {
	shared := make([]registry.ProjectSetting, 0, len(settings))
	for _, setting := range settings {
		if registry.SharedProjectID(setting.Project) {
			shared = append(shared, setting)
		}
	}
	return shared
}

// dashboardProjectRules is a project's rules as last set; Host is the name
// of the host they were set on.
type dashboardProjectRules struct {
	Text      string    `json:"text"`
	ChangedBy string    `json:"changedBy,omitempty"`
	ChangedAt time.Time `json:"changedAt"`
	Host      string    `json:"host"`
}

func setProjectSettings(projects []dashboardProject, settings []registry.ProjectSetting, hostName func(string) string) {
	values := map[[2]string]string{}
	rules := map[string]*dashboardProjectRules{}
	for _, setting := range settings {
		values[[2]string{setting.Project, setting.Name}] = setting.Value
		if setting.Name == registry.ProjectSettingRules && setting.Value != "" {
			rules[setting.Project] = &dashboardProjectRules{Text: setting.Value, ChangedBy: setting.ChangedBy, ChangedAt: setting.ChangedAt.UTC(), Host: hostName(setting.OriginHost)}
		}
	}
	for i := range projects {
		projects[i].MCP = registry.ProjectMCPOn
		if value, ok := values[[2]string{projects[i].ID, registry.ProjectSettingMCP}]; ok {
			projects[i].MCP = value
		}
		projects[i].WorktreeBase = values[[2]string{projects[i].ID, registry.ProjectSettingWorktreeBase}]
		projects[i].WorktreePrefix = values[[2]string{projects[i].ID, registry.ProjectSettingWorktreePrefix}]
		projects[i].Rules = rules[projects[i].ID]
		if accounts, err := registry.ParseProjectAccounts(values[[2]string{projects[i].ID, registry.ProjectSettingAccounts}]); err == nil && len(accounts) > 0 {
			projects[i].Accounts = accounts
		}
	}
}

func (d *Daemon) hostNames() func(string) string {
	names := map[string]string{}
	local := d.localHost()
	names[local.ID] = local.Name
	if paired, err := d.Registry.ListHosts(); err == nil {
		for _, host := range paired {
			names[host.ID] = host.Name
		}
	}
	return func(id string) string {
		if name, ok := names[id]; ok {
			return name
		}
		return id
	}
}
