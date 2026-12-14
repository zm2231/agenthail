package cli

import (
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"strings"

	"github.com/zm2231/agenthail/internal/daemonapi"
)

const signalUsage = `usage: agenthail signal <condition> <message> [--project <name|id>] [--json]`

func (a *App) cmdSignal(args []string) error {
	positional := stripFlags(args)
	if len(positional) < 2 {
		return errors.New(signalUsage)
	}
	condition := strings.TrimSpace(positional[0])
	message, err := messageText(strings.Join(positional[1:], " "))
	if err != nil {
		return err
	}
	if condition == "" || strings.TrimSpace(message) == "" {
		return errors.New(signalUsage)
	}
	ctx, cancel, err := a.timedContext(args, controlCommandTimeout)
	if err != nil {
		return err
	}
	defer cancel()
	project := flagVal(args, "--project")
	reply, err := a.agentScope(ctx, daemonapi.ScopeRequest{Action: "condition-signal", Project: project})
	if err != nil {
		return err
	}
	if reply != nil && reply.ProjectID != "" {
		project = reply.ProjectID
	}
	caller, err := a.sender(ctx, "")
	if err != nil {
		return err
	}
	client, err := a.daemonAPI()
	if err != nil {
		return fmt.Errorf("a signal goes through the daemon, which reaches every paired host: %w", err)
	}
	payload := map[string]any{"action": "condition-signal", "condition": condition, "message": message, "projectId": project}
	caller.mark(payload)
	data, status, err := client.actionReceipt(ctx, payload)
	if err != nil {
		return err
	}
	if status != http.StatusOK {
		return actionError(data)
	}
	var receipt struct {
		Condition string               `json:"condition"`
		Woken     int                  `json:"woken"`
		Hosts     []channelHostOutcome `json:"hosts"`
	}
	if err := json.Unmarshal(data, &receipt); err != nil {
		return err
	}
	if hasFlag(args, "--json") {
		return emit(receipt)
	}
	fmt.Printf("Signaled %q: woke %d waiting session(s)\n", receipt.Condition, receipt.Woken)
	for _, host := range receipt.Hosts {
		if host.State != "reached" {
			fmt.Printf("  [%s] host %s: %s\n", strings.ToUpper(host.State), host.Name, host.Detail)
		}
	}
	return nil
}
