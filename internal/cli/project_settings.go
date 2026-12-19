package cli

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"

	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
)

var projectSettingWords = map[string]map[string]string{
	registry.ProjectSettingMCP: {
		registry.ProjectMCPOn:  "Claude sessions started outside Agenthail get the Agenthail tools",
		registry.ProjectMCPOff: "Claude sessions started outside Agenthail get no Agenthail tools",
	},
}

func (a *App) cmdProjectSetting(ctx context.Context, client *daemonAPIClient, positional []string, jsonOut bool) error {
	if len(positional) != 3 || projectSettingWords[positional[0]][positional[2]] == "" {
		return fmt.Errorf("%s", projectUsage)
	}
	target, err := a.settingTarget(ctx, client, positional[1])
	if err != nil {
		return err
	}
	var answer struct {
		Setting struct {
			Project string `json:"project"`
			Name    string `json:"name"`
			Value   string `json:"value"`
		} `json:"setting"`
	}
	if err := a.gatedProjectAction(ctx, client, map[string]any{"action": "project-setting", "projectId": target.ID, "setting": positional[0], "value": positional[2]}, &answer); err != nil {
		return err
	}
	if jsonOut {
		return emit(answer)
	}
	where := "on this host"
	if registry.SharedProjectID(answer.Setting.Project) {
		where = "on every paired host"
	}
	fmt.Printf("%s: %s, %s\n", target.DisplayName, projectSettingWords[answer.Setting.Name][answer.Setting.Value], where)
	return nil
}

func (a *App) settingTarget(ctx context.Context, client *daemonAPIClient, selector string) (projectRef, error) {
	if hosts.ProjectKey(selector) {
		return projectRef{ID: selector, DisplayName: selector}, nil
	}
	if info, err := os.Stat(selector); err == nil && info.IsDir() {
		folder, err := filepath.Abs(selector)
		if err != nil {
			return projectRef{}, err
		}
		found, err := a.projectOf(folder)
		if err != nil {
			return projectRef{}, err
		}
		return projectRef{ID: found.ID, DisplayName: found.DisplayName}, nil
	}
	projects, err := daemonProjects(ctx, client)
	if err != nil {
		return projectRef{}, err
	}
	project, err := resolveProject(projects, selector)
	if err != nil {
		return projectRef{}, err
	}
	return projectRef{ID: project.ID, DisplayName: project.DisplayName}, nil
}

func (a *App) cmdProjectWorktreeSetting(ctx context.Context, client *daemonAPIClient, positional []string, clear, jsonOut bool) error {
	value := ""
	switch {
	case clear && len(positional) == 2:
	case !clear && len(positional) == 3 && positional[2] != "":
		value = positional[2]
	default:
		return fmt.Errorf("%s", projectUsage)
	}
	target, err := a.settingTarget(ctx, client, positional[1])
	if err != nil {
		return err
	}
	var answer struct {
		Setting struct {
			Project string `json:"project"`
			Name    string `json:"name"`
			Value   string `json:"value"`
		} `json:"setting"`
	}
	if err := a.gatedProjectAction(ctx, client, map[string]any{"action": "project-setting", "projectId": target.ID, "setting": positional[0], "value": value}, &answer); err != nil {
		return err
	}
	if jsonOut {
		return emit(answer)
	}
	where := "on this host"
	if registry.SharedProjectID(answer.Setting.Project) {
		where = "on every paired host"
	}
	fmt.Printf("%s: %s, %s\n", target.DisplayName, worktreeSettingWords(answer.Setting.Name, answer.Setting.Value), where)
	return nil
}

func worktreeSettingWords(name, value string) string {
	switch {
	case name == registry.ProjectSettingWorktreeBase && value == "":
		return "worktree sessions start from the HEAD of the folder they are started from"
	case name == registry.ProjectSettingWorktreeBase:
		return "worktree sessions start from " + value
	case value == "":
		return "worktree branches start with ah/"
	default:
		return "worktree branches start with " + value
	}
}

func (p projectRow) worktreeNotes() []string {
	var notes []string
	if p.WorktreeBase != "" {
		notes = append(notes, worktreeSettingWords(registry.ProjectSettingWorktreeBase, p.WorktreeBase))
	}
	if p.WorktreePrefix != "" {
		notes = append(notes, worktreeSettingWords(registry.ProjectSettingWorktreePrefix, p.WorktreePrefix))
	}
	return notes
}

type projectAccountPin struct {
	Proxy   string `json:"proxy"`
	Account string `json:"account"`
	Label   string `json:"label"`
}

func projectAccountWords(provider string, pin *projectAccountPin) string {
	surface := map[string]string{"claude": "Claude", "codex": "Codex"}[provider]
	if pin == nil {
		return surface + " sessions start on whichever account their proxy chooses"
	}
	name := pin.Label
	if name == "" {
		name = pin.Account
	}
	return fmt.Sprintf("%s sessions start on %s through proxy %s", surface, name, pin.Proxy)
}

func (a *App) cmdProjectAccountSetting(ctx context.Context, client *daemonAPIClient, args, positional []string, jsonOut bool) error {
	clear := hasFlag(args, "--clear")
	value := ""
	switch {
	case clear && len(positional) == 3:
	case !clear && len(positional) == 4 && positional[3] != "":
		value = positional[3]
	default:
		return fmt.Errorf("%s", projectUsage)
	}
	provider := positional[2]
	if provider != "claude" && provider != "codex" {
		return fmt.Errorf("%s", projectUsage)
	}
	target, err := a.settingTarget(ctx, client, positional[1])
	if err != nil {
		return err
	}
	var answer struct {
		Setting struct {
			Project string `json:"project"`
			Name    string `json:"name"`
			Value   string `json:"value"`
		} `json:"setting"`
	}
	payload := map[string]any{"action": "project-setting", "projectId": target.ID, "setting": registry.ProjectSettingAccounts, "surface": provider, "value": value}
	if proxy := flagVal(args, "--proxy"); proxy != "" {
		payload["proxy"] = proxy
	}
	if err := a.gatedProjectAction(ctx, client, payload, &answer); err != nil {
		return err
	}
	if jsonOut {
		return emit(answer)
	}
	var accounts map[string]*projectAccountPin
	if answer.Setting.Value != "" {
		if err := json.Unmarshal([]byte(answer.Setting.Value), &accounts); err != nil {
			return fmt.Errorf("decode the accounts of %s: %w", target.DisplayName, err)
		}
	}
	where := "on this host"
	if registry.SharedProjectID(answer.Setting.Project) {
		where = "on every paired host"
	}
	fmt.Printf("%s: %s, %s\n", target.DisplayName, projectAccountWords(provider, accounts[provider]), where)
	return nil
}

func (p projectRow) accountNotes() []string {
	var notes []string
	for _, provider := range []string{"claude", "codex"} {
		if pin := p.Accounts[provider]; pin != nil {
			notes = append(notes, projectAccountWords(provider, pin))
		}
	}
	return notes
}
