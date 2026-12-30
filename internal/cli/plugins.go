package cli

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"slices"
	"strings"
	"time"
)

const pluginsUsage = "usage: agenthail plugins [list] | allow <plugin> --project <project> | disallow <plugin> --project <project> | on <plugin> [--project <project>] | off <plugin> [--project <project>], each with [--json]"

type pluginsView struct {
	Plugins []struct {
		Name    string  `json:"name"`
		Title   string  `json:"title"`
		Home    string  `json:"home"`
		Allowed bool    `json:"allowed"`
		Running bool    `json:"running"`
		Problem *string `json:"problem"`
	} `json:"plugins"`
	Changers []string `json:"changers"`
	Switches []struct {
		Plugin string `json:"plugin"`
		Place  string `json:"place"`
		On     bool   `json:"on"`
	} `json:"switches"`
	Skipped []struct {
		Plugin string `json:"plugin"`
		Part   string `json:"part"`
		Why    string `json:"why"`
	} `json:"skipped"`
}

func (a *App) cmdPlugins(args []string) error {
	positional := stripFlags(args)
	named := strings.TrimSpace(flagVal(args, "--project"))
	asJSON := hasFlag(args, "--json")
	ctx, cancel := context.WithTimeout(context.Background(), 45*time.Second)
	defer cancel()
	client, err := a.daemonAPI()
	if err != nil {
		return err
	}
	sub := "list"
	if len(positional) > 0 {
		sub = positional[0]
	}
	if sub == "list" && len(positional) <= 1 {
		data, _, err := client.call(ctx, http.MethodGet, "/api/v1/plugins", nil, nil, nil)
		if err != nil {
			return err
		}
		if asJSON {
			fmt.Println(string(data))
			return nil
		}
		return printPlugins(data)
	}
	actions := map[string]string{"allow": "allow", "disallow": "allow", "on": "switch", "off": "switch"}
	if actions[sub] == "" || len(positional) != 2 {
		return errors.New(pluginsUsage)
	}
	if a.agentEnvironment() {
		return errors.New("only the person allows a plugin or turns one on or off; ask them to run this")
	}
	project := ""
	if named != "" {
		if project, err = a.ledgerKey(named); err != nil {
			return err
		}
	}
	if actions[sub] == "allow" && project == "" {
		return errors.New("name the plugin's project with --project; one in ~/.agenthail/plugins needs no allowing")
	}
	body := map[string]any{"action": actions[sub], "plugin": positional[1], "project": project, "on": sub == "allow" || sub == "on"}
	if _, _, err := client.call(ctx, http.MethodPost, "/api/v1/plugins", nil, body, nil); err != nil {
		return err
	}
	if asJSON {
		fmt.Println(`{"ok":true}`)
		return nil
	}
	done := map[string]string{"allow": "may run", "disallow": "no longer runs", "on": "is on", "off": "is off"}[sub]
	where := "everywhere"
	if project != "" {
		where = "in " + named
	}
	fmt.Printf("[plugins] %s %s %s\n", positional[1], done, where)
	return nil
}

func printPlugins(data []byte) error {
	var view pluginsView
	if err := json.Unmarshal(data, &view); err != nil {
		return err
	}
	where := func(place string) string {
		if place == "" {
			return "everywhere"
		}
		return strings.TrimPrefix(place, "project:")
	}
	if len(view.Plugins)+len(view.Changers) == 0 {
		fmt.Println("[plugins] none; they go in ~/.agenthail/plugins/<name>/ or a project's .agenthail/plugins/<name>/")
		return nil
	}
	names := []string{}
	for _, plugin := range view.Plugins {
		state := "on"
		switch {
		case !plugin.Allowed:
			state = "waiting: agenthail plugins allow " + plugin.Name + " --project " + where(plugin.Home)
		case plugin.Problem != nil:
			state = "problem: " + *plugin.Problem
		case !plugin.Running:
			state = "not running"
		}
		fmt.Printf("%s  %s  %s\n", plugin.Name, where(plugin.Home), state)
		names = append(names, plugin.Name)
	}
	for _, id := range view.Changers {
		if !slices.Contains(names, id) {
			fmt.Printf("%s  everywhere  extension\n", id)
		}
	}
	for _, one := range view.Switches {
		if !one.On {
			fmt.Printf("  %s is off: %s\n", one.Plugin, where(one.Place))
		}
	}
	for _, one := range view.Skipped {
		fmt.Printf("  %s couldn't change %s: %s\n", one.Plugin, one.Part, one.Why)
	}
	return nil
}
