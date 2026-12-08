package cli

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/url"
	"sort"
	"strings"
	"time"

	"github.com/google/uuid"
	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/surface"
)

const extensionsUsage = "usage: agenthail extensions [list] | build \"<what it should do>\" [--agent claude|codex] | call <id> <action> [--input <json>] | run <id> <job> | install <id> | approve <id> | ledgers <id> +<project> -<project> ... | reload | history [<id>] | undo <rev> | key <id> <mount> (--key-file <path> | --key-env <name> | --keychain-service <service> --keychain-account <account> | --key-command -- <argv...> | --clear), each with [--json]"

type extensionsListView struct {
	Host       string `json:"host"`
	HostError  string `json:"hostError"`
	Extensions []struct {
		ID    string `json:"id"`
		Label string `json:"label"`
		State string `json:"state"`
		Error string `json:"error"`
		Page  *struct {
			Port      int    `json:"port"`
			Entry     string `json:"entry"`
			Published bool   `json:"published"`
			Error     string `json:"error"`
		} `json:"page"`
		Capabilities []string `json:"capabilities"`
		Ledgers      []string `json:"ledgers"`
		Pending      []string `json:"pendingCapabilities"`
		Actions      []string `json:"actions"`
		Tools        []string `json:"tools"`
		ToolsNote    string   `json:"toolsNote"`
		Jobs         map[string]struct {
			LastRun   time.Time `json:"lastRun"`
			LastError string    `json:"lastError"`
		} `json:"jobs"`
		EventError string `json:"lastEventError"`
		Differs    bool   `json:"differsFromShipped"`
		Mounts     []struct {
			Name      string `json:"name"`
			Label     string `json:"label"`
			Port      int    `json:"port"`
			Entry     string `json:"entry"`
			Upstream  string `json:"upstream"`
			State     string `json:"state"`
			Error     string `json:"error"`
			Published bool   `json:"published"`
			Key       string `json:"key"`
			Signin    bool   `json:"signin"`
		} `json:"mounts"`
	} `json:"extensions"`
}

func (a *App) cmdExtensions(args []string) error {
	args, command, err := splitKeyCommand(args)
	if err != nil {
		return err
	}
	positional := stripFlags(args)
	sub := "list"
	if len(positional) > 0 {
		sub = positional[0]
	}
	timeout := 45 * time.Second
	if sub == "run" {
		timeout = 11 * time.Minute
	}
	ctx, cancel := context.WithTimeout(context.Background(), timeout)
	defer cancel()
	client, err := a.daemonAPI()
	if err != nil {
		return err
	}
	asJSON := hasFlag(args, "--json")
	caller := ""
	if a.agentEnvironment() && (sub == "approve" || sub == "key" || sub == "ledgers" || sub == "call" || sub == "run") {
		if caller, err = a.agentCaller(ctx); err != nil {
			return err
		}
	}
	var data []byte
	switch {
	case sub == "build" && len(positional) >= 2:
		if a.agentEnvironment() {
			if caller, err = a.agentCaller(ctx); err != nil {
				return err
			}
		}
		return a.buildExtension(ctx, client, strings.Join(positional[1:], " "), flagVal(args, "--agent"), caller, asJSON)
	case sub == "call" && len(positional) == 3:
		input, inputErr := extensionCallInput(flagVal(args, "--input"))
		if inputErr != nil {
			return inputErr
		}
		data, _, err = client.call(ctx, http.MethodPost, "/api/v1/extensions/"+url.PathEscape(positional[1])+"/call", nil, map[string]any{"action": positional[2], "input": input, "sessionId": caller}, nil)
		if err == nil && !asJSON {
			return printExtensionCall(data)
		}
	case sub == "run" && len(positional) == 3:
		data, _, err = client.call(ctx, http.MethodPost, "/api/v1/extensions/"+url.PathEscape(positional[1])+"/call", nil, map[string]any{"job": positional[2], "sessionId": caller}, nil)
		if err == nil && !asJSON {
			return printExtensionCall(data)
		}
	case sub == "list" && len(positional) <= 1:
		data, _, err = client.call(ctx, http.MethodGet, "/api/v1/extensions", nil, nil, nil)
	case sub == "install" && len(positional) == 2:
		data, _, err = client.call(ctx, http.MethodPost, "/api/v1/extensions", nil, map[string]any{"action": "install", "id": positional[1]}, nil)
		if err == nil && !asJSON {
			fmt.Printf("[extensions] installed %s; it does nothing until you approve it: agenthail extensions approve %s\n", positional[1], positional[1])
		}
	case sub == "reload" && len(positional) == 1:
		data, _, err = client.call(ctx, http.MethodPost, "/api/v1/extensions", nil, map[string]any{"action": "reload"}, nil)
	case sub == "approve" && len(positional) == 2:
		data, _, err = client.call(ctx, http.MethodPost, "/api/v1/extensions", nil, map[string]any{"action": "approve", "id": positional[1], "sessionId": caller}, nil)
	case sub == "ledgers" && len(positional) >= 3:
		add, remove := []string{}, []string{}
		for _, change := range positional[2:] {
			switch {
			case strings.HasPrefix(change, "+") && len(change) > 1:
				add = append(add, change[1:])
			case strings.HasPrefix(change, "-") && len(change) > 1:
				remove = append(remove, change[1:])
			default:
				return errors.New(extensionsUsage)
			}
		}
		data, _, err = client.call(ctx, http.MethodPost, "/api/v1/extensions", nil, map[string]any{"action": "ledgers", "id": positional[1], "add": add, "remove": remove, "sessionId": caller}, nil)
	case sub == "history" && len(positional) <= 2:
		query := url.Values{}
		if len(positional) == 2 {
			query.Set("id", positional[1])
		}
		data, _, err = client.call(ctx, http.MethodGet, "/api/v1/extensions/history", query, nil, nil)
		if err == nil && !asJSON {
			return printExtensionHistory(data)
		}
	case sub == "undo" && len(positional) == 2:
		data, _, err = client.call(ctx, http.MethodPost, "/api/v1/extensions/history/"+url.PathEscape(positional[1])+"/undo", nil, nil, nil)
		if err == nil && !asJSON {
			return printExtensionUndo(data)
		}
	case sub == "key" && len(positional) == 3:
		ref, refErr := keyRefFromFlags(args, command)
		if refErr != nil {
			return refErr
		}
		if (ref == nil) != hasFlag(args, "--clear") {
			return errors.New(extensionsUsage)
		}
		data, _, err = client.call(ctx, http.MethodPost, "/api/v1/extensions", nil, map[string]any{"action": "key", "id": positional[1], "mount": positional[2], "key": ref, "sessionId": caller}, nil)
	default:
		return errors.New(extensionsUsage)
	}
	if err != nil {
		return err
	}
	if asJSON {
		fmt.Println(string(data))
		return nil
	}
	var view extensionsListView
	if err := json.Unmarshal(data, &view); err != nil {
		return err
	}
	fmt.Print(describeExtensions(view))
	return nil
}

func describeExtensions(view extensionsListView) string {
	var out strings.Builder
	if view.Host != "running" {
		fmt.Fprintf(&out, "[extensions] host %s", view.Host)
		if view.HostError != "" {
			fmt.Fprintf(&out, ": %s", view.HostError)
		}
		out.WriteString("\n")
	}
	if len(view.Extensions) == 0 {
		out.WriteString("[extensions] none in ~/.agenthail/extensions\n")
	}
	for _, ext := range view.Extensions {
		fmt.Fprintf(&out, "%s  %s  %s\n", ext.ID, ext.State, ext.Label)
		if ext.Error != "" {
			fmt.Fprintf(&out, "  error: %s\n", ext.Error)
		}
		if ext.Differs {
			fmt.Fprintf(&out, "  differs from the version Agenthail ships, so it was not updated (agenthail extensions install %s restores the shipped files; remove any files you added)\n", ext.ID)
		}
		if page := ext.Page; page != nil {
			switch {
			case page.Error != "":
				fmt.Fprintf(&out, "  page: %s\n", page.Error)
			case page.Port > 0:
				fmt.Fprintf(&out, "  page: http://127.0.0.1:%d%s", page.Port, page.Entry)
				if page.Published {
					out.WriteString(", on the tailnet")
				}
				out.WriteString("\n")
			}
		}
		if len(ext.Capabilities) > 0 {
			fmt.Fprintf(&out, "  holds: %s\n", strings.Join(ext.Capabilities, ", "))
		}
		if len(ext.Ledgers) > 0 {
			fmt.Fprintf(&out, "  ledgers: %s\n", strings.Join(ext.Ledgers, ", "))
		}
		if len(ext.Pending) > 0 {
			fmt.Fprintf(&out, "  waits for approval: %s (agenthail extensions approve %s)\n", strings.Join(ext.Pending, ", "), ext.ID)
		}
		if len(ext.Actions) > 0 {
			fmt.Fprintf(&out, "  actions: %s\n", strings.Join(ext.Actions, ", "))
		}
		if len(ext.Tools) > 0 {
			fmt.Fprintf(&out, "  tools: %s\n", strings.Join(ext.Tools, ", "))
		}
		if ext.ToolsNote != "" {
			fmt.Fprintf(&out, "  %s\n", ext.ToolsNote)
		}
		names := make([]string, 0, len(ext.Jobs))
		for name := range ext.Jobs {
			names = append(names, name)
		}
		sort.Strings(names)
		for _, name := range names {
			job := ext.Jobs[name]
			line := "never ran"
			if !job.LastRun.IsZero() {
				line = "last ran " + job.LastRun.Local().Format(time.DateTime)
			}
			if job.LastError != "" {
				line += ", failed: " + job.LastError
			}
			fmt.Fprintf(&out, "  job %s: %s\n", name, line)
		}
		if ext.EventError != "" {
			fmt.Fprintf(&out, "  last event handler error: %s\n", ext.EventError)
		}
		for _, mount := range ext.Mounts {
			fmt.Fprintf(&out, "  mount %s (%s): %s, %s", mount.Name, mount.Label, mount.State, mount.Upstream)
			if mount.Port > 0 {
				fmt.Fprintf(&out, " on port %d%s", mount.Port, mount.Entry)
			}
			if mount.Published {
				out.WriteString(", on the tailnet")
			}
			out.WriteString("\n")
			switch {
			case mount.Error != "":
				fmt.Fprintf(&out, "    error: %s\n", mount.Error)
			case mount.State == "pending":
				fmt.Fprintf(&out, "    waits for approval (agenthail extensions approve %s)\n", ext.ID)
			case mount.Key != "":
				fmt.Fprintf(&out, "    key: %s\n", mount.Key)
			case mount.Signin:
				fmt.Fprintf(&out, "    signs in once you name its key (agenthail extensions key %s %s --key-file <path>)\n", ext.ID, mount.Name)
			}
		}
	}
	return out.String()
}

type extensionChangeView struct {
	Rev        string    `json:"rev"`
	Time       time.Time `json:"time"`
	Title      string    `json:"title"`
	Extensions []struct {
		ID      string   `json:"id"`
		Created bool     `json:"created"`
		Removed bool     `json:"removed"`
		Added   []string `json:"added"`
		Updated []string `json:"updated"`
		Deleted []string `json:"deleted"`
	} `json:"extensions"`
}

func printExtensionHistory(data []byte) error {
	var view struct {
		Changes []extensionChangeView `json:"changes"`
	}
	if err := json.Unmarshal(data, &view); err != nil {
		return err
	}
	if len(view.Changes) == 0 {
		fmt.Println("[extensions] no history yet")
	}
	for _, change := range view.Changes {
		fmt.Printf("%s  %s  %s\n", change.Rev, change.Time.Local().Format(time.DateTime), change.Title)
		for _, files := range change.Extensions {
			what := "changed"
			switch {
			case files.Created:
				what = "created"
			case files.Removed:
				what = "removed"
			}
			fmt.Printf("  %s %s:", what, files.ID)
			for _, list := range []struct {
				mark  string
				files []string
			}{{"+", files.Added}, {"~", files.Updated}, {"-", files.Deleted}} {
				for _, file := range list.files {
					fmt.Printf(" %s%s", list.mark, file)
				}
			}
			fmt.Println()
		}
	}
	return nil
}

func printExtensionUndo(data []byte) error {
	var view struct {
		Undone  extensionChangeView `json:"undone"`
		Removed []string            `json:"removed"`
	}
	if err := json.Unmarshal(data, &view); err != nil {
		return err
	}
	fmt.Printf("[extensions] undid %s (%s)\n", view.Undone.Rev, view.Undone.Title)
	if len(view.Removed) > 0 {
		fmt.Printf("[extensions] removed %s with its tables and approvals\n", strings.Join(view.Removed, ", "))
	}
	return nil
}

func printExtensionCall(data []byte) error {
	var view struct {
		Result   json.RawMessage `json:"result"`
		Ran      string          `json:"ran"`
		Tree     string          `json:"tree"`
		Reloaded bool            `json:"reloaded"`
	}
	if err := json.Unmarshal(data, &view); err != nil {
		return err
	}
	if view.Reloaded {
		fmt.Println("[extensions] loaded the folder as it is now")
	}
	fmt.Printf("[extensions] %s ran ok\n", view.Ran)
	if view.Tree == "" {
		fmt.Println("[extensions] not recorded as a check: the folder changed or the extensions reloaded while it ran; run it again")
	}
	if len(view.Result) > 0 {
		fmt.Println(string(view.Result))
	}
	return nil
}

func (a *App) buildExtension(ctx context.Context, client *daemonAPIClient, message, agent, caller string, asJSON bool) error {
	if agent == "" {
		agent = "claude"
	}
	if agent != "claude" && agent != "codex" {
		return errors.New("--agent is claude or codex")
	}
	data, _, err := client.call(ctx, http.MethodPost, "/api/v1/extensions/build", nil, map[string]any{"message": message, "surface": agent, "sessionId": caller}, http.Header{"Idempotency-Key": []string{"cli-" + uuid.NewString()}, daemonapi.ActionActorHeader: []string{daemonapi.CLIActor}})
	if err != nil {
		return err
	}
	if asJSON {
		fmt.Println(string(data))
		return nil
	}
	var view struct {
		Session *surface.Session `json:"session"`
		Error   json.RawMessage  `json:"error"`
	}
	if err := json.Unmarshal(data, &view); err != nil {
		return err
	}
	if view.Session == nil {
		if text := createErrorText(view.Error); text != "" {
			return errors.New(text)
		}
		return errors.New("the builder did not start")
	}
	fmt.Printf("[extensions] started %s:%s in ~/.agenthail/extensions; talk to it with agenthail send %s:%s \"...\"\n", view.Session.Surface, view.Session.ID, view.Session.Surface, view.Session.ID)
	fmt.Println("[extensions] its changes take effect as it makes them; undo one with agenthail extensions undo <rev>")
	return nil
}

func extensionCallInput(raw string) (json.RawMessage, error) {
	if strings.TrimSpace(raw) == "" {
		return json.RawMessage("{}"), nil
	}
	var value any
	if err := json.Unmarshal([]byte(raw), &value); err != nil {
		return nil, fmt.Errorf("--input must be JSON, like --input '{\"day\":\"today\"}': %v", err)
	}
	return json.RawMessage(raw), nil
}
