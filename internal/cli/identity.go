package cli

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"os"
	"strconv"
	"strings"

	"github.com/zm2231/agenthail/internal/broadcast"

	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/daemonctl"
	"github.com/zm2231/agenthail/internal/delivery"
	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/notify"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func (a *App) resolveDisplay(sessionID string) string {
	if a.registry() != nil {
		if target, err := a.registry().ReplyTarget(sessionID); err == nil && target != "" {
			return target
		}
	}
	return a.sessionLabel(sessionID)
}

func (a *App) sendTarget(sess *surface.Session) string {
	return delivery.Dispatcher{Registry: a.registry()}.Display(sess)
}

// sessionLabel names a session by its surface and name, or its id, never by
// an alias.
func (a *App) sessionLabel(sessionID string) string {
	if a.registry() != nil {
		if sfc, name, _, err := a.registry().GetSession(sessionID); err == nil && name != "" {
			return fmt.Sprintf("%s/%s", sfc, truncate(name, 20))
		}
	}
	return truncate(sessionID, 24)
}

func (a *App) cmdIdentify(args []string) error {
	if a.registry() == nil {
		return fmt.Errorf("registry not available")
	}
	if len(args) == 0 {
		return a.identifyList()
	}
	if args[0] == "list" {
		if len(args) != 1 {
			return fmt.Errorf("usage: agenthail identify list")
		}
		return a.identifyList()
	}
	if args[0] == "rm" || args[0] == "remove" || args[0] == "unidentify" {
		if len(args) != 2 {
			return fmt.Errorf("usage: agenthail identify rm <name>")
		}
		name := strings.TrimPrefix(args[1], "@")
		ctx := context.Background()
		owner, err := a.registry().LookupAlias(name)
		if errors.Is(err, sql.ErrNoRows) {
			return fmt.Errorf("@%s names no session", name)
		}
		if err != nil {
			return err
		}
		if err := a.controlScopeOf(ctx, owner); err != nil {
			return err
		}
		if err := a.sessionAliasAction(ctx, owner, map[string]any{"alias": "", "unalias": name}); err != nil {
			return err
		}
		fmt.Printf("removed @%s\n", name)
		return nil
	}
	if len(args) != 2 {
		return fmt.Errorf("usage: agenthail identify <target> <name>")
	}
	target := args[0]
	name := strings.TrimPrefix(args[1], "@")
	ctx := context.Background()
	sess, _, remote, err := a.resolveAnyTarget(ctx, target)
	if err != nil {
		return err
	}
	if err := a.controlScope(ctx, sess, remote); err != nil {
		return err
	}
	if remote != nil {
		return a.identifyRemote(ctx, remote, name)
	}
	if err := a.sessionAliasAction(ctx, sess.ID, map[string]any{"alias": name}); err != nil {
		return err
	}
	fmt.Printf("@%s -> %s (%s)\n", name, truncate(sess.ID, 24), sess.Surface)
	return nil
}

// sessionAliasAction refuses with no daemon running: only the daemon
// announces a name change to open apps.
func (a *App) sessionAliasAction(ctx context.Context, sessionID string, payload map[string]any) error {
	client, err := a.daemonAPI()
	if err != nil {
		return err
	}
	payload["action"], payload["sessionId"] = "alias", sessionID
	_, _, err = client.action(ctx, payload)
	return err
}

func (a *App) identifyList() error {
	rows, err := a.registry().ListAliases()
	if err != nil {
		return err
	}
	if len(rows) == 0 {
		fmt.Println("(no names set; use: agenthail identify <target> <name>)")
		return nil
	}
	for _, r := range rows {
		fmt.Printf("@%-20s %s\n", r.Name, a.sessionLabel(r.SessionID))
	}
	return nil
}

func (a *App) cmdChannel(args []string) error {
	if a.registry() == nil {
		return fmt.Errorf("registry not available")
	}
	if len(args) == 0 {
		return fmt.Errorf("usage: agenthail channel <create|add|rm|rename|list|send> ...")
	}
	ctx := context.Background()
	switch args[0] {
	case "create":
		if len(args) != 2 {
			return fmt.Errorf("usage: agenthail channel create <name>")
		}
		name := strings.TrimPrefix(args[1], "#")
		if err := broadcast.ValidateChannelName(a.registry(), name); err != nil {
			return err
		}
		if err := a.personAction(ctx, daemonapi.PersonActionAPI, map[string]any{"action": "channel-create", "channel": name}); err != nil {
			return err
		}
		id, err := a.registry().CreateChannel(name)
		if err != nil {
			return err
		}
		fmt.Printf("created channel #%s (id %s)\n", name, id)
		return nil
	case "rename":
		if len(args) != 3 {
			return fmt.Errorf("usage: agenthail channel rename <channel> <new-name>")
		}
		name, newName := strings.TrimPrefix(args[1], "#"), strings.TrimPrefix(args[2], "#")
		if err := broadcast.ValidateChannelName(a.registry(), newName); err != nil {
			return err
		}
		if err := a.personAction(ctx, daemonapi.PersonActionAPI, map[string]any{"action": "channel-rename", "channel": name, "newChannel": newName}); err != nil {
			return err
		}
		if err := a.registry().RenameChannel(name, newName); err != nil {
			return err
		}
		fmt.Printf("renamed #%s to #%s\n", name, newName)
		return nil
	case "add":
		if len(args) != 3 {
			return fmt.Errorf("usage: agenthail channel add <channel> <target>")
		}
		channelName := strings.TrimPrefix(args[1], "#")
		member, label, err := a.channelMember(ctx, args[2], true)
		if err != nil {
			return err
		}
		if err := a.personAction(ctx, daemonapi.PersonActionAPI, map[string]any{"action": "channel-add", "channel": channelName, "targetId": member}); err != nil {
			return err
		}
		if err := a.registry().AddToChannel(channelName, member); err != nil {
			return err
		}
		fmt.Printf("added %s to #%s\n", label, channelName)
		return nil
	case "rm", "remove":
		if len(args) != 3 {
			return fmt.Errorf("usage: agenthail channel rm <channel> <target|--all>")
		}
		channelName := strings.TrimPrefix(args[1], "#")
		if args[2] == "--all" || args[2] == "-a" {
			if err := a.personAction(ctx, daemonapi.PersonActionAPI, map[string]any{"action": "channel-delete", "channel": channelName}); err != nil {
				return err
			}
			if err := a.registry().DeleteChannel(channelName); err != nil {
				return err
			}
			fmt.Printf("deleted channel #%s\n", channelName)
			return nil
		}
		member, label, err := a.channelMember(ctx, args[2], false)
		if err != nil {
			return err
		}
		if err := a.personAction(ctx, daemonapi.PersonActionAPI, map[string]any{"action": "channel-remove", "channel": channelName, "targetId": member}); err != nil {
			return err
		}
		if err := a.registry().RemoveFromChannel(channelName, member); err != nil {
			return err
		}
		fmt.Printf("removed %s from #%s\n", label, channelName)
		return nil
	case "list":
		if len(args) > 2 || len(args) == 2 && args[1] != "--json" {
			return fmt.Errorf("usage: agenthail channel list [--json]")
		}
		return a.channelList(len(args) == 2)
	case "send", "broadcast":
		if len(args) < 3 {
			return fmt.Errorf("usage: agenthail channel send <channel> \"message\" [--from <name>] [--json]")
		}
		var fromLabel string
		var msgParts []string
		positionalOnly, jsonOut := false, false
		for i := 2; i < len(args); i++ {
			if args[i] == "--" {
				positionalOnly = true
				continue
			}
			if !positionalOnly && args[i] == "--json" {
				jsonOut = true
				continue
			}
			if !positionalOnly && args[i] == "--from" && i+1 < len(args) {
				fromLabel = args[i+1]
				i++
				continue
			}
			msgParts = append(msgParts, args[i])
		}
		message := strings.Join(msgParts, " ")
		if message == "" {
			return fmt.Errorf("message is empty")
		}
		return a.channelSend(ctx, args[1], message, fromLabel, jsonOut)
	default:
		return fmt.Errorf("unknown channel subcommand '%s'", args[0])
	}
}

func (a *App) cmdRelay(args []string) error {
	if a.registry() == nil {
		return fmt.Errorf("registry not available")
	}
	if len(args) == 0 {
		return fmt.Errorf("usage: agenthail relay <add|list|edit|pause|resume|rm> ...")
	}
	switch args[0] {
	case "add":
		positional := stripFlags(args)
		if len(positional) < 3 || len(positional) > 4 {
			return fmt.Errorf("usage: agenthail relay add <from-target> <to-target> [regex] [--once] [--when turn_finished|goal_completed]")
		}
		ctx := context.Background()
		pattern := ".*"
		if len(positional) > 3 {
			pattern = positional[3]
		}
		once := hasFlag(args, "--once")
		handoff := flagVal(args, "--when")
		if handoff == "" {
			handoff = registry.HandoffTurnFinished
		}
		fromSess, fromAdapter, fromRemote, err := a.resolveAnyTarget(ctx, positional[1])
		if err != nil {
			return fmt.Errorf("from-target: %w", err)
		}
		toSess, toAdapter, toRemote, err := a.resolveDeliveryTarget(ctx, positional[2])
		if err != nil {
			return fmt.Errorf("to-target: %w", err)
		}
		if err := a.personAction(ctx, daemonapi.PersonActionAPI, map[string]any{"action": "relay-add", "fromId": relayEnd(fromSess, fromRemote), "toId": relayEnd(toSess, toRemote), "pattern": pattern, "once": once, "handoff": handoff}); err != nil {
			return err
		}
		if fromRemote != nil || toRemote != nil {
			return a.addHostRelay(ctx, fromSess, fromRemote, toSess, toRemote, pattern, once, handoff)
		}
		if err := a.ensureWritableTarget(ctx, toSess, toAdapter); err != nil {
			return fmt.Errorf("to-target: %w", err)
		}
		if err := a.registry().PrepareRelaySource(ctx, fromAdapter, fromSess, handoff); err != nil {
			return fmt.Errorf("relay source: %w", err)
		}
		id, err := a.registry().AddRelayRoute(fromSess.ID, toSess.ID, pattern, once, handoff)
		if err != nil {
			return err
		}
		if _, ok := daemonctl.IsRunning(); !ok {
			fmt.Fprintf(os.Stderr, "warning: daemon is not running; relay will not fire until you start it (agenthail daemon start)\n")
		}
		mode := "persistent"
		if once {
			mode = "once"
		}
		fmt.Printf("relay #%d: %s -> %s (pattern /%s/, %s, %s)\n",
			id, a.resolveDisplay(fromSess.ID), a.resolveDisplay(toSess.ID), pattern, mode, handoff)
		return nil
	case "list":
		if len(stripFlags(args)) != 1 {
			return fmt.Errorf("usage: agenthail relay list [--json]")
		}
		routes, err := a.registry().ListRoutes()
		if err != nil {
			return err
		}
		ctx, cancel, err := a.deadlineContext(a.DefaultTimeout)
		if err != nil {
			return err
		}
		defer cancel()
		remote, remoteErr := a.pairedHostRelays(ctx)
		if hasFlag(args, "--json") {
			return emit(map[string]any{"relays": routes, "hosts": remote})
		}
		printRelay := func(prefix string, r registry.RouteRow) {
			lastFired := "never"
			if r.LastFiredAt != "" {
				lastFired = r.LastFiredAt
			}
			mode := "persistent"
			if r.Once {
				mode = "once"
			}
			state := "active"
			switch {
			case !r.Active:
				state = "complete"
			case r.Paused:
				state = "paused since " + r.PausedAt
			}
			fmt.Printf("%s#%-3d %s -> %s /%s/ %s %s fires=%d last-fired=%s when=%s pending=%d error=%q\n",
				prefix, r.ID, a.sessionDisplay(r.FromSession), a.sessionDisplay(r.ToSession), r.Pattern, mode, state, r.FireCount, lastFired, r.Handoff, r.PendingCount, r.LastError)
		}
		listed := len(routes)
		for _, r := range routes {
			printRelay("", r)
		}
		for _, host := range remote {
			if host.Error != "" {
				fmt.Printf("host %s: relays unavailable: %s\n", host.Host, host.Error)
				continue
			}
			for _, r := range host.Relays {
				printRelay(host.Host+hosts.Separator, r)
				listed++
			}
		}
		if remoteErr != nil {
			fmt.Fprintf(os.Stderr, "paired hosts' relays unavailable: %s\n", remoteErr)
		}
		if listed == 0 {
			fmt.Println("(no relays; use: agenthail relay add <from> <to> [regex])")
		}
		return nil
	case "rm", "remove", "delete":
		if len(args) != 2 {
			return fmt.Errorf("usage: agenthail relay rm <id|host::id>")
		}
		if _, err := a.relayAction(args[1], "relay-remove", nil); err != nil {
			return err
		}
		fmt.Printf("removed relay %s\n", args[1])
		return nil
	case "pause":
		if len(args) != 2 {
			return fmt.Errorf("usage: agenthail relay pause <id|host::id>")
		}
		if _, err := a.relayAction(args[1], "relay-pause", nil); err != nil {
			return err
		}
		fmt.Printf("paused relay %s; replies queued before the pause still arrive\n", args[1])
		return nil
	case "resume":
		if len(args) != 2 {
			return fmt.Errorf("usage: agenthail relay resume <id|host::id>")
		}
		data, err := a.relayAction(args[1], "relay-resume", nil)
		if err != nil {
			return err
		}
		var resumed struct {
			Skipped int64 `json:"skipped"`
		}
		if err := json.Unmarshal(data, &resumed); err != nil {
			return fmt.Errorf("read resume result: %w", err)
		}
		replies := "replies"
		if resumed.Skipped == 1 {
			replies = "reply"
		}
		fmt.Printf("resumed relay %s; skipped %d %s its source sent while paused\n", args[1], resumed.Skipped, replies)
		return nil
	case "edit":
		positional := stripFlags(args)
		if len(positional) != 2 {
			return fmt.Errorf("usage: agenthail relay edit <id|host::id> [--to <target>] [--pattern <regex>] [--once|--persistent] [--when turn_finished|goal_completed]")
		}
		change := map[string]any{}
		if to := flagVal(args, "--to"); to != "" {
			toSess, _, toRemote, err := a.resolveDeliveryTarget(context.Background(), to)
			if err != nil {
				return fmt.Errorf("to-target: %w", err)
			}
			change["toId"] = relayEnd(toSess, toRemote)
		}
		if pattern := flagVal(args, "--pattern"); pattern != "" {
			change["pattern"] = pattern
		}
		switch {
		case hasFlag(args, "--once") && hasFlag(args, "--persistent"):
			return fmt.Errorf("--once and --persistent contradict each other")
		case hasFlag(args, "--once"):
			change["once"] = true
		case hasFlag(args, "--persistent"):
			change["once"] = false
		}
		if when := flagVal(args, "--when"); when != "" {
			change["handoff"] = when
		}
		if len(change) == 0 {
			return fmt.Errorf("nothing to change; give --to, --pattern, --once, --persistent or --when")
		}
		if _, err := a.relayAction(positional[1], "relay-edit", change); err != nil {
			return err
		}
		fmt.Printf("changed relay %s\n", positional[1])
		return nil
	default:
		return fmt.Errorf("unknown relay subcommand '%s'", args[0])
	}
}

func (a *App) cmdDaemon(args []string) error {
	if len(args) == 2 && args[0] == "notify" {
		switch args[1] {
		case "on", "enable":
			status, err := notify.Enable()
			if err != nil {
				return err
			}
			fmt.Printf("desktop notifications: enabled (%s)\n", status.Authorization)
			return nil
		case "off", "disable":
			if err := notify.Disable(); err != nil {
				return err
			}
			fmt.Println("desktop notifications: disabled")
			return nil
		case "status":
			status := notify.CurrentStatus()
			state := "disabled"
			if status.Enabled {
				state = "enabled"
			}
			fmt.Printf("desktop notifications: %s (%s)\n", state, status.Authorization)
			if status.Error != "" {
				fmt.Printf("native app: unavailable (%s)\n", status.Error)
			}
			return nil
		case "test":
			status := notify.CurrentStatus()
			if !status.Enabled {
				return fmt.Errorf("desktop notifications are not enabled (%s)", status.Authorization)
			}
			if err := notify.Notify("Agenthail", "Native notifications are ready.", "", ""); err != nil {
				return err
			}
			fmt.Println("test notification sent")
			return nil
		case "settings":
			return notify.OpenSettings()
		default:
			return fmt.Errorf("usage: agenthail daemon notify <on|off|status|test|settings>")
		}
	}
	if len(args) != 1 {
		return fmt.Errorf("usage: agenthail daemon <start|stop|restart|status|install|uninstall> | daemon notify <on|off|status|test|settings>")
	}
	switch args[0] {
	case "start":
		return a.daemonStart()
	case "stop":
		return a.daemonStop()
	case "restart":
		return a.daemonRestart()
	case "status":
		return a.daemonStatus()
	case "install":
		return a.daemonInstallService()
	case "uninstall":
		return a.daemonUninstallService()
	default:
		return fmt.Errorf("unknown daemon subcommand '%s'", args[0])
	}
}

func (a *App) relayAction(ref, action string, change map[string]any) ([]byte, error) {
	hostRef, relay, qualified := hosts.Split(ref)
	if !qualified {
		relay = ref
	}
	id, err := strconv.ParseInt(strings.TrimPrefix(relay, "#"), 10, 64)
	if err != nil || id <= 0 {
		return nil, fmt.Errorf("invalid relay id %q", ref)
	}
	payload := map[string]any{"action": action, "relayId": id}
	for key, value := range change {
		payload[key] = value
	}
	if qualified {
		payload["host"] = hostRef
	}
	ctx := context.Background()
	if err := a.personAction(ctx, daemonapi.PersonActionAPI, payload); err != nil {
		return nil, err
	}
	client, err := a.daemonAPI()
	if err != nil {
		return nil, err
	}
	data, status, err := client.action(ctx, payload)
	if err != nil {
		return nil, err
	}
	if status != http.StatusOK {
		return nil, actionError(data)
	}
	return data, nil
}
