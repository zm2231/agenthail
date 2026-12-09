package cli

import (
	"context"
	"fmt"
	"io"
	"os"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/zm2231/agenthail/internal/registry"
)

type projectRules struct {
	Text      string    `json:"text"`
	ChangedBy string    `json:"changedBy,omitempty"`
	ChangedAt time.Time `json:"changedAt"`
	Host      string    `json:"host"`
}

func (a *App) cmdProjectRules(ctx context.Context, client *daemonAPIClient, args, positional []string, jsonOut bool) error {
	file, clear := flagVal(args, "--file"), hasFlag(args, "--clear")
	if len(positional) != 2 || file != "" && clear {
		return fmt.Errorf("%s", projectUsage)
	}
	target, err := a.settingTarget(ctx, client, positional[1])
	if err != nil {
		return err
	}
	if file == "" && !clear {
		return a.showProjectRules(ctx, client, target, jsonOut)
	}
	text := ""
	if file != "" {
		if text, err = readRulesFile(file); err != nil {
			return err
		}
		if text == "" {
			return fmt.Errorf("%s is empty; clear the rules with --clear", file)
		}
	}
	var answer struct {
		Setting struct {
			Project   string `json:"project"`
			Value     string `json:"value"`
			ChangedBy string `json:"changedBy"`
		} `json:"setting"`
	}
	if err := a.gatedProjectAction(ctx, client, map[string]any{"action": "project-setting", "projectId": target.ID, "setting": registry.ProjectSettingRules, "value": text, "sourceSessionId": a.callerSessionID()}, &answer); err != nil {
		return err
	}
	if jsonOut {
		return emit(answer)
	}
	where := "on this host"
	if registry.SharedProjectID(answer.Setting.Project) {
		where = "on every paired host"
	}
	if answer.Setting.Value == "" {
		fmt.Printf("%s: rules cleared %s\n", target.DisplayName, where)
		return nil
	}
	fmt.Printf("%s: rules set %s (%d bytes); every session in the project is given them when it starts, and running ones at their next turn\n", target.DisplayName, where, len(answer.Setting.Value))
	return nil
}

func (a *App) callerSessionID() string {
	if session := a.callerSession(); session != nil {
		return session.ID
	}
	return ""
}

func readRulesFile(path string) (string, error) {
	var data []byte
	var err error
	if path == "-" {
		data, err = io.ReadAll(io.LimitReader(os.Stdin, registry.ProjectRulesLimit*4))
	} else {
		data, err = os.ReadFile(path)
	}
	if err != nil {
		return "", fmt.Errorf("read the rules: %w", err)
	}
	if !utf8.Valid(data) {
		return "", fmt.Errorf("the rules are not UTF-8 text")
	}
	text := strings.TrimSpace(string(data))
	if len(text) > registry.ProjectRulesLimit {
		return "", fmt.Errorf("the rules are %d bytes; at most %d fit", len(text), registry.ProjectRulesLimit)
	}
	return text, nil
}

func (a *App) showProjectRules(ctx context.Context, client *daemonAPIClient, target projectRef, jsonOut bool) error {
	projects, err := daemonProjects(ctx, client)
	if err != nil {
		return err
	}
	var rules *projectRules
	for _, project := range projects {
		if project.ID == target.ID {
			rules = project.Rules
		}
	}
	if jsonOut {
		return emit(map[string]any{"project": target.ID, "rules": rules})
	}
	if rules == nil {
		fmt.Printf("%s has no rules\n", target.DisplayName)
		return nil
	}
	setBy := rules.ChangedBy
	if setBy == "" {
		setBy = "the person"
	}
	fmt.Printf("%s rules, set by %s on %s, %s:\n\n%s\n", target.DisplayName, setBy, rules.Host, rules.ChangedAt.Local().Format(time.DateTime), rules.Text)
	return nil
}
