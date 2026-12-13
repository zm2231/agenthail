package cli

import (
	"fmt"
)

const threadAccountUsage = "usage: agenthail thread account <target> <account id|auto|project> [--json]"

type threadAccountView struct {
	Account string `json:"account"`
	Label   string `json:"label"`
	Source  string `json:"source"`
}

func (v threadAccountView) words() string {
	name := v.Label
	if name == "" {
		name = v.Account
	}
	switch {
	case v.Account == "" && v.Source == "session":
		return "Automatic (this session)"
	case v.Account == "":
		return "Automatic"
	case v.Source == "project":
		return name + " (project)"
	default:
		return name + " (this session)"
	}
}

func (a *App) cmdThreadAccount(args []string) error {
	positional := stripFlags(args)
	if len(positional) != 3 || positional[2] == "" {
		return fmt.Errorf("%s", threadAccountUsage)
	}
	account := positional[2]
	if account == "project" {
		account = ""
	}
	answer, err := a.threadSessionAction(positional[1], map[string]any{"action": "session-account", "account": account})
	if err != nil {
		return err
	}
	if hasFlag(args, "--json") {
		return emit(answer)
	}
	var view threadAccountView
	if raw, ok := answer["account"].(map[string]any); ok {
		view.Account, _ = raw["account"].(string)
		view.Label, _ = raw["label"].(string)
		view.Source, _ = raw["source"].(string)
	}
	fmt.Printf("%s: %s\n", positional[1], view.words())
	return nil
}
