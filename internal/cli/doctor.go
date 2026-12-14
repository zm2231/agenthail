package cli

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/acphost"
	"github.com/zm2231/agenthail/internal/agentswitch"
	"github.com/zm2231/agenthail/internal/claudehooks"
	"github.com/zm2231/agenthail/internal/claudemcp"
	"github.com/zm2231/agenthail/internal/daemonctl"
	"github.com/zm2231/agenthail/internal/dashconfig"
	"github.com/zm2231/agenthail/internal/nodehost"
	"github.com/zm2231/agenthail/internal/permissions"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/signin"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/codexsurface"
)

func (a *App) cmdDoctor(args []string) error {
	if len(stripFlags(args)) != 0 {
		return fmt.Errorf("usage: agenthail doctor [--json]")
	}
	ctx := context.Background()
	type doctorResult struct {
		Surface           string                 `json:"surface"`
		Capabilities      []string               `json:"capabilities"`
		Sessions          int                    `json:"sessions"`
		WritePath         string                 `json:"writePath"`
		OK                bool                   `json:"ok"`
		Error             string                 `json:"error,omitempty"`
		SigninOff         string                 `json:"signinOff,omitempty"`
		SigninUnavailable string                 `json:"signinUnavailable,omitempty"`
		AgentOff          string                 `json:"agentOff,omitempty"`
		AgentUnavailable  string                 `json:"agentUnavailable,omitempty"`
		Runtime           *surface.RuntimeStatus `json:"runtime,omitempty"`
	}
	var results []doctorResult
	failures := 0
	home, _ := os.UserHomeDir()
	_, settingsErr := dashconfig.Load()
	modes, modesErr := dashconfig.LoadAgentModes()
	for _, e := range a.Surfaces {
		if !surface.Listed(e.Surface) {
			continue
		}
		caps := e.Surface.Capabilities()
		var enabled []string
		if caps.Send {
			enabled = append(enabled, "send")
		}
		if caps.Stream {
			enabled = append(enabled, "stream")
		}
		if caps.Reply {
			enabled = append(enabled, "reply")
		}
		if caps.Goal {
			enabled = append(enabled, "goal")
		}
		if caps.GoalSet {
			enabled = append(enabled, "goalSet")
		}
		if caps.GoalStatus {
			enabled = append(enabled, "goalStatus")
		}
		if caps.Compact {
			enabled = append(enabled, "compact")
		}
		if caps.Model {
			enabled = append(enabled, "model")
		}
		if caps.Interrupt {
			enabled = append(enabled, "interrupt")
		}
		if caps.Steer {
			enabled = append(enabled, "steer")
		}
		mode := modes.AgentMode(e.Name)
		_, local := e.Surface.(surface.LocalAgent)
		if local && modesErr != nil {
			results = append(results, doctorResult{Surface: e.Name, Capabilities: enabled, WritePath: "checked immediately before delivery", Error: fmt.Sprintf("whether %s is turned on or off cannot be read until %s is fixed: %s", e.Name, dashconfig.Path(), modesErr)})
			failures++
			continue
		}
		if off := surface.AgentTurnedOff(e.Surface, mode); off != nil {
			results = append(results, doctorResult{Surface: e.Name, Capabilities: enabled, WritePath: "checked immediately before delivery", OK: true, AgentOff: off.Error()})
			continue
		}
		var healthErr error
		if checker, ok := e.Surface.(surface.HealthChecker); ok {
			healthErr = checker.Health(ctx)
		}
		var sessions []surface.Session
		var err error
		signinOff, signinUnavailable := "", ""
		if signin.IsOff(healthErr) {
			signinOff = healthErr.Error()
			healthErr = nil
		}
		if signin.IsUnavailable(healthErr) {
			signinUnavailable = healthErr.Error()
			healthErr = nil
		}
		if healthErr == nil {
			sessions, err = e.Surface.List(ctx)
		} else {
			err = healthErr
		}
		if signin.IsOff(err) {
			signinOff = err.Error()
			err = nil
		}
		if signin.IsUnavailable(err) {
			signinUnavailable = err.Error()
			err = nil
		}
		if local {
			switch checked := surface.AgentHealth(e.Surface, mode, err); {
			case agentswitch.IsUnavailable(checked):
				results = append(results, doctorResult{Surface: e.Name, Capabilities: enabled, WritePath: "checked immediately before delivery", OK: true, AgentUnavailable: checked.Error()})
				continue
			case agentswitch.IsMissing(checked):
				results = append(results, doctorResult{Surface: e.Name, Capabilities: enabled, WritePath: "checked immediately before delivery", Error: checked.Error()})
				failures++
				continue
			}
		}
		result := doctorResult{Surface: e.Name, Capabilities: enabled, Sessions: len(sessions), WritePath: "checked immediately before delivery", OK: err == nil, SigninOff: signinOff, SigninUnavailable: signinUnavailable}
		if provider, ok := e.Surface.(surface.RuntimeStatusProvider); ok {
			forward := a.attachCodexForward(e.Surface)
			runtimeStatus := provider.RuntimeStatus(ctx)
			if forward != nil {
				runtimeStatus.Notes = append(runtimeStatus.Notes, codexShareNotes(runtimeStatus, forward, codexsurface.RunningDesktopPID() > 0)...)
			}
			if runtimeStatus.Name != "" {
				if runtimeStatus.Reachable && !runtimeStatus.Durable && runtimeStatus.Backend == "pid" && a.isDaemonServiceLoaded() {
					runtimeStatus.Durable = true
					runtimeStatus.Problem = ""
					runtimeStatus.Detail = "supervised by Agenthail across reboot"
					runtimeStatus.Remediation = ""
				}
				result.Runtime = &runtimeStatus
				if runtimeStatus.Backend == "desktop" {
					result.WritePath = "direct input verified per target before delivery"
				}
				if !runtimeStatus.Reachable || !runtimeStatus.Durable {
					result.OK = false
					if err == nil {
						if runtimeStatus.Reachable {
							err = fmt.Errorf("%s is reachable but unsupervised", runtimeStatus.Name)
						} else if runtimeStatus.Detail != "" {
							err = fmt.Errorf("%s is unavailable: %s", runtimeStatus.Name, runtimeStatus.Detail)
						} else {
							err = fmt.Errorf("%s is unavailable", runtimeStatus.Name)
						}
					}
				}
			}
		}
		if err != nil {
			result.Error = err.Error()
			failures++
		}
		results = append(results, result)
	}
	signins := a.signinStatus(ctx)
	if settingsErr != nil {
		settingsErr = fmt.Errorf("%s cannot be read; until it is fixed new sessions can be refused and queued messages wait for an idle session rather than steer: %w", dashconfig.Path(), settingsErr)
		failures++
	}
	var agentProblems []string
	_, problems := acphost.LoadAgents(home)
	for _, problem := range problems {
		agentProblems = append(agentProblems, problem.Error())
	}
	failures += len(agentProblems)
	claudeRoots, claudeRootsErr := surface.ClaudeConfigRoots(home)
	if claudeRootsErr != nil {
		failures++
	}
	mcpSocket := map[string]string{"path": daemonctl.MCPSocketPath()}
	if err := nodehost.CheckSocketPath(mcpSocket["path"]); err != nil {
		mcpSocket["problem"] = err.Error()
	}
	claudeHookStates := map[string]string{}
	claudeMCPStates := map[string]string{}
	claudeInbound := map[string]surface.ClaudeInbound{}
	for _, root := range claudeRoots {
		claudeInbound[root] = surface.ReadClaudeInbound(root, "")
		state, err := claudehooks.AllStateAt(filepath.Join(root, "settings.json"))
		if err != nil {
			state = claudehooks.Missing
		}
		claudeHookStates[root] = state
		off, err := surface.ClaudeRootMCPOff(home, root)
		if err == nil {
			state, err = claudeMCPState(claudeMCPConfig{root: root, path: surface.ClaudeGlobalConfigPath(home, root), off: off}, relayExecutable())
		}
		if err != nil {
			state = "unknown: " + err.Error()
		}
		claudeMCPStates[root] = state
	}
	remoteControl := map[string]string{}
	if a.claudeRemoteControlAvailable() {
		settings, _ := surface.ReadClaudeRemoteControl(home)
		for _, setting := range settings {
			remoteControl[setting.Root] = describeRemoteControlAtStartup(setting)
		}
	}
	codexHooks := ""
	if executable, err := os.Executable(); err == nil {
		callCtx, cancel := context.WithTimeout(ctx, 30*time.Second)
		codexHooks, _ = codexsurface.CodexContextState(callCtx, codexsurface.CodexHomeFromEnv(), executable)
		cancel()
	}
	codexMCP := ""
	if off, err := surface.CodexMCPOff(home); err != nil {
		codexMCP = "unknown: " + err.Error()
	} else {
		callCtx, cancel := context.WithTimeout(ctx, 30*time.Second)
		if codexMCP, err = codexMCPState(callCtx, codexsurface.CodexHomeFromEnv(), off, relayExecutable()); err != nil {
			codexMCP = "unknown: " + err.Error()
		}
		cancel()
	}
	claudeConfigRoots, _ := a.claudeConfigRoots(ctx)
	service := a.service()
	serviceProblems := service.Problems()
	if serviceProblems == nil {
		serviceProblems = []serviceProblem{}
	}
	build, buildProblem := a.checkDaemonBuild(ctx)
	if buildProblem != nil {
		serviceProblems = append(serviceProblems, *buildProblem)
	}
	var grants *permissions.Report
	var grantsErr error
	if runtime.GOOS == "darwin" {
		var report permissions.Report
		callCtx, cancel := context.WithTimeout(ctx, 15*time.Second)
		report, grantsErr = a.daemonPermissions(callCtx)
		cancel()
		grants = &report
	}
	personName, personSet := "", false
	hookProblems := []promptHookProblem{}
	var hookErr, syncErr error
	var syncHealth []ledgerSyncHealth
	var push pushHealth
	var pushErr error
	var remoteMCP remoteMCPHealth
	var remoteMCPErr error
	var connection connectionHealth
	var connectionErr error
	hostCtx, cancelHosts := context.WithTimeout(ctx, 15*time.Second)
	hostProblems, hostsErr := a.hostPairingProblems(hostCtx)
	cancelHosts()
	if r := a.registry(); r != nil {
		push, pushErr = pushHealthOf(r, time.Now())
		remoteMCP, remoteMCPErr = remoteMCPHealthOf(r, time.Now())
		connection, connectionErr = connectionHealthOf(r, time.Now())
		callCtx, cancel := context.WithTimeout(ctx, 15*time.Second)
		syncHealth, syncErr = a.ledgerSyncHealth(callCtx, r)
		cancel()
		personName, _ = r.PersonName()
		setting, _ := r.PersonNameSetting()
		personSet = setting != ""
		var problems []promptHookProblem
		callCtx, cancel = context.WithTimeout(ctx, 30*time.Second)
		problems, hookErr = ledgerPromptHookProblems(callCtx, r)
		cancel()
		hookProblems = append(hookProblems, problems...)
	}
	ledgerFailures := 0
	for _, problem := range hookProblems {
		if problem.EnabledProject != "" || hookErr != nil {
			ledgerFailures++
		}
	}
	if hookErr != nil && ledgerFailures == 0 {
		ledgerFailures = 1
	}
	syncFailures := 0
	for _, h := range syncHealth {
		if h.problem() {
			syncFailures++
		}
	}
	if syncErr != nil {
		syncFailures++
	}
	pushFailures := len(push.Problems)
	if pushErr != nil {
		pushFailures++
	}
	callCtx, cancel := context.WithTimeout(ctx, 15*time.Second)
	projectNotes, heldLinks, projectsErr := a.doctorProjectNotes(callCtx)
	cancel()
	var notCarried []registry.ProjectMoveRefusal
	var notCarriedErr error
	var droppedRelays []registry.DroppedRelay
	var droppedRelaysErr error
	var silentHosts []registry.SilentHost
	var silentHostsErr error
	if r := a.registry(); r != nil {
		notCarried, notCarriedErr = r.ProjectMoveRefusals()
		droppedRelays, droppedRelaysErr = r.DroppedRelays()
		silentHosts, silentHostsErr = r.SilentHostSessions(silentHostAfter, time.Now())
	}
	uiProblems, uiErr := a.uiConfProblems()
	install := a.installMethod(runtime.GOOS)
	simulators := doctorSimulators(ctx)
	if hasFlag(args, "--json") {
		report := map[string]any{"ok": failures == 0 && len(serviceProblems) == 0 && ledgerFailures == 0 && syncFailures == 0 && pushFailures == 0 && heldLinks == 0 && len(notCarried) == 0 && notCarriedErr == nil && len(hostProblems) == 0, "projectLinks": projectNotes, "projectHistoryNotCarried": notCarried, "hostPairing": hostProblems, "push": push, "ledgerSync": syncHealth, "person": map[string]any{"name": personName, "set": personSet}, "surfaces": results, "daemon": map[string]any{"supervisor": service.Name(), "problems": serviceProblems, "build": build}, "claudeConfigDirs": claudeRoots, "claudeHooks": claudeHookStates, "mcpSocket": mcpSocket, "claudeMCP": claudeMCPStates, "claudeCrossSessionInbound": claudeInbound, "claudeRemoteControlAtStartup": remoteControl, "codexHooks": codexHooks, "codexMCP": codexMCP, "claudeConfigRoots": claudeConfigRoots, "signin": signins, "ledgerPromptHookProblems": hookProblems}
		if hookErr != nil {
			report["ledgerPromptHooksError"] = hookErr.Error()
		}
		if syncErr != nil {
			report["ledgerSyncError"] = syncErr.Error()
		}
		if pushErr != nil {
			report["pushError"] = pushErr.Error()
		}
		report["remoteMcp"] = remoteMCP
		if remoteMCPErr != nil {
			report["remoteMcpError"] = remoteMCPErr.Error()
		}
		if hostsErr != nil {
			report["hostPairingError"] = hostsErr.Error()
		}
		report["connection"] = connection
		report["install"] = install
		if simulators != nil {
			report["simulators"] = simulators
		}
		report["relaysNotTakenOverOnMove"] = droppedRelays
		if droppedRelaysErr != nil {
			report["relaysNotTakenOverOnMoveError"] = droppedRelaysErr.Error()
		}
		report["sessionsHeldForSilentHosts"] = silentHosts
		if silentHostsErr != nil {
			report["sessionsHeldForSilentHostsError"] = silentHostsErr.Error()
		}
		report["uiConf"] = map[string]any{"problems": uiProblems}
		if uiErr != nil {
			report["uiConfError"] = uiErr.Error()
		}
		if projectsErr != nil {
			report["projectLinksError"] = projectsErr.Error()
		}
		if notCarriedErr != nil {
			report["projectHistoryNotCarriedError"] = notCarriedErr.Error()
		}
		if settingsErr != nil {
			report["settingsError"] = settingsErr.Error()
		}
		if len(agentProblems) > 0 {
			report["acpAgentProblems"] = agentProblems
		}
		if connectionErr != nil {
			report["connectionError"] = connectionErr.Error()
		}
		if claudeRootsErr != nil {
			report["claudeConfigError"] = claudeRootsErr.Error()
		}
		if grantsErr != nil {
			report["permissionsError"] = grantsErr.Error()
		} else if grants != nil {
			report["permissions"] = grants
		}
		if err := emit(report); err != nil {
			return err
		}
	} else {
		if personName != "" {
			fmt.Println(describePersonName(personName, personSet))
		}
		if settingsErr != nil {
			fmt.Printf("settings: %s\n", settingsErr)
		}
		for _, problem := range agentProblems {
			fmt.Printf("ACP agents: %s; that entry is skipped\n", problem)
		}
		if claudeRootsErr != nil {
			fmt.Printf("claude config: %s\n", claudeRootsErr)
		}
		for _, root := range claudeRoots {
			label := "claude config"
			described, ok := surface.ClaudeConfigRootFor(claudeConfigRoots, root)
			if ok {
				label += " (" + claudeRootSourceLabel(described.Source) + ")"
			}
			fmt.Printf("%s: %s\n", label, root)
			if ok {
				fmt.Printf("  %s\n", describeClaudeConfigRoot(described, time.Now()))
			}
			switch claudeHookStates[root] {
			case claudehooks.Missing:
				fmt.Printf("  hooks: missing; terminal prompts can't be answered from Agenthail, terminal sessions aren't told who they are, and turns you type in a terminal push Needs you to your devices, until you run: agenthail hooks install\n")
			case claudehooks.Outdated:
				fmt.Printf("  hooks: outdated; terminal prompts may not reach Agenthail, terminal sessions may not be told who they are, and turns you type in a terminal may push Needs you to your devices, until you run: agenthail hooks install\n")
			}
			switch state := claudeMCPStates[root]; state {
			case claudemcp.Installed, claudeMCPOff:
			case claudeMCPOffInstalled:
				fmt.Printf("  agenthail MCP server: claudeConfigDirs turns it off for this root, but its entry is still there; the daemon takes it out, or run: agenthail mcp uninstall\n")
			case claudemcp.Missing, claudemcp.Outdated:
				fmt.Printf("  agenthail MCP server: %s; sessions started outside Agenthail don't have its tools until you run: agenthail mcp install\n", state)
			case claudemcp.Dangling:
				fmt.Printf("  agenthail MCP server: its command no longer exists, so Claude shows a failed server at every start; run agenthail mcp install, or agenthail mcp uninstall if Agenthail is gone\n")
			case claudemcp.Taken:
				fmt.Printf("  agenthail MCP server: another server is named agenthail in %s; rename it, then run: agenthail mcp install\n", surface.ClaudeGlobalConfigPath(home, root))
			default:
				fmt.Printf("  agenthail MCP server: %s\n", state)
			}
			if state, ok := remoteControl[root]; ok {
				fmt.Printf("  remote control at startup: %s\n", state)
			}
			if held := claudeInbound[root].HoldsLeadMessages(root); held != "" {
				fmt.Printf("  cross-session messages: %s\n", held)
			}
		}
		if problem := mcpSocket["problem"]; problem != "" {
			fmt.Printf("MCP socket: unavailable, so Claude sessions started outside Agenthail get no Agenthail tools: %s\n", problem)
		}
		for _, problem := range hookProblems {
			fmt.Println(problem)
		}
		if hookErr != nil {
			fmt.Printf("ledger prompt hooks: unknown (%s)\n", hookErr)
		}
		for _, h := range syncHealth {
			fmt.Println(h)
		}
		if syncErr != nil {
			fmt.Printf("ledger sync: unknown (%s)\n", syncErr)
		}
		for _, problem := range hostProblems {
			fmt.Println(problem)
		}
		if hostsErr != nil {
			fmt.Printf("[host] pairings: unknown (%s)\n", hostsErr)
		}
		if pushErr != nil {
			fmt.Printf("push: unknown (%s)\n", pushErr)
		} else {
			fmt.Println(push)
		}
		if remoteMCPErr != nil {
			fmt.Printf("remote mcp: unknown (%s)\n", remoteMCPErr)
		} else {
			fmt.Println(remoteMCP)
		}
		if connectionErr != nil {
			fmt.Printf("connection: unknown (%s)\n", connectionErr)
		} else {
			fmt.Println(connection)
		}
		if projectsErr != nil {
			fmt.Printf("project links: unknown (%s)\n", projectsErr)
		}
		for _, note := range projectNotes {
			fmt.Printf("project %s\n", note)
		}
		for _, refusal := range notCarried {
			fmt.Printf("project %s\n", notCarriedLine(refusal))
		}
		if notCarriedErr != nil {
			fmt.Printf("project history: unknown (%s)\n", notCarriedErr)
		}
		for _, dropped := range droppedRelays {
			fmt.Printf("session %s moved here on %s: %s\n", dropped.SessionID, dropped.At.Local().Format(time.DateTime), dropped.Reason())
		}
		if droppedRelaysErr != nil {
			fmt.Printf("relays of moved sessions: unknown (%s)\n", droppedRelaysErr)
		}
		for _, host := range silentHosts {
			fmt.Println(silentHostLine(host))
		}
		if silentHostsErr != nil {
			fmt.Printf("sessions held for silent hosts: unknown (%s)\n", silentHostsErr)
		}
		if uiErr != nil {
			fmt.Printf("ui.conf: unknown (%s)\n", uiErr)
		}
		for _, problem := range uiProblems {
			fmt.Printf("%s (line skipped)\n", problem)
		}
		switch codexHooks {
		case codexsurface.CodexHooksMissing:
			fmt.Printf("codex hooks: missing; Codex sessions, including the ones Agenthail starts, aren't told who they are, and turns you type into Codex push Needs you to your devices, until you run: agenthail hooks install codex\n")
		case codexsurface.CodexHooksOutdated:
			fmt.Printf("codex hooks: outdated; Codex sessions may not be told who they are, and turns you type into Codex may push Needs you to your devices, until you run: agenthail hooks install codex\n")
		case codexsurface.CodexHooksUntrusted:
			fmt.Printf("codex hooks: Codex hook not trusted yet: run agenthail hooks install codex or trust it in Codex\n")
		}
		switch codexMCP {
		case "", codexsurface.CodexRelayInstalled, claudeMCPOff:
		case claudeMCPOffInstalled:
			fmt.Printf("codex MCP server: codexMCP turns it off, but its entry is still there; the daemon takes it out, or run: agenthail mcp uninstall\n")
		case codexsurface.CodexRelayMissing, codexsurface.CodexRelayOutdated:
			fmt.Printf("codex MCP server: %s; Codex sessions started outside Agenthail don't have its tools until you run: agenthail mcp install\n", codexMCP)
		case codexsurface.CodexRelayDangling:
			fmt.Printf("codex MCP server: its command no longer exists, so Codex shows a failed server at every start; run agenthail mcp install, or agenthail mcp uninstall if Agenthail is gone\n")
		case codexsurface.CodexRelayTaken:
			fmt.Printf("codex MCP server: another server is named %s in the Codex config; rename it, then run: agenthail mcp install\n", codexsurface.CodexRelayServerName)
		default:
			fmt.Printf("codex MCP server: %s\n", codexMCP)
		}
		fmt.Printf("install: %s\n", install)
		if line := simulatorsLine(simulators); line != "" {
			fmt.Println(line)
		}
		if build != nil {
			fmt.Printf("[daemon] build: %s\n", build.Detail)
		}
		if len(serviceProblems) > 0 {
			fmt.Printf("[daemon] supervisor: %s\n", service.Name())
			for _, problem := range serviceProblems {
				fmt.Printf("  problem: %s\n", problem.Detail)
				fmt.Printf("  fix: %s\n", problem.Fix)
			}
		}
		if grantsErr != nil {
			fmt.Printf("[permissions] unknown: %s\n", grantsErr)
		} else if grants != nil {
			printPermissions(*grants)
		}
		for _, status := range signins {
			fmt.Printf("[sign-in] %s: %s\n", status.ID, describeSignin(status))
			if status.Problem != "" {
				fmt.Printf("  problem: %s\n", status.Problem)
			}
			if status.Unavailable != "" {
				fmt.Printf("  unavailable: %s\n", status.Unavailable)
			}
			fmt.Printf("  change: agenthail signin use %s <profile|auto|none>, or Settings > Browser Sign-in\n", status.ID)
		}
		for _, result := range results {
			fmt.Printf("[%s] capabilities: %s\n", result.Surface, strings.Join(result.Capabilities, ", "))
			if result.Runtime != nil {
				state := "unavailable"
				if result.Runtime.Reachable && result.Runtime.Durable {
					state = "reachable and durable"
				} else if result.Runtime.Reachable {
					state = "reachable but unsupervised"
				}
				fmt.Printf("  runtime: %s", state)
				if result.Runtime.Backend != "" {
					fmt.Printf(" via %s", result.Runtime.Backend)
				}
				if result.Runtime.Detail != "" {
					fmt.Printf(" (%s)", result.Runtime.Detail)
				}
				fmt.Println()
				if line := appServerLine(result.Runtime.AppServer); line != "" {
					fmt.Printf("  app-server: %s\n", line)
				}
				if result.Runtime.Remediation != "" {
					fmt.Printf("  fix: %s\n", result.Runtime.Remediation)
				}
				for _, note := range result.Runtime.Notes {
					fmt.Printf("  note: %s\n", note.Message)
					if note.Remediation != "" {
						fmt.Printf("    fix: %s\n", note.Remediation)
					}
				}
			}
			if result.SigninOff != "" {
				fmt.Printf("  sign-in off: %s\n", result.SigninOff)
			}
			if result.SigninUnavailable != "" {
				fmt.Printf("  sign-in unavailable: %s\n", result.SigninUnavailable)
			}
			if result.AgentOff != "" {
				fmt.Printf("  off: %s\n", result.AgentOff)
			} else if result.AgentUnavailable != "" {
				fmt.Printf("  unavailable: %s\n", result.AgentUnavailable)
			} else if result.OK {
				fmt.Printf("  sessions: %d\n", result.Sessions)
				fmt.Printf("  writes: %s\n", result.WritePath)
			} else {
				fmt.Printf("  list: ERR %s\n", result.Error)
			}
		}
	}
	if len(serviceProblems) > 0 {
		return fmt.Errorf("doctor found %d unhealthy surface(s) and %d daemon problem(s)", failures, len(serviceProblems))
	}
	if failures > 0 {
		return fmt.Errorf("doctor found %d unhealthy surface(s)", failures)
	}
	if pushFailures > 0 {
		return fmt.Errorf("doctor found %d push notification problem(s), or could not check them", pushFailures)
	}
	if syncFailures > 0 {
		return fmt.Errorf("doctor found %d ledger(s) not syncing with their owner, or could not check them", syncFailures)
	}
	if heldLinks > 0 {
		return fmt.Errorf("doctor found %d project link(s) this host holds without applying", heldLinks)
	}
	if len(notCarried) > 0 || notCarriedErr != nil {
		return fmt.Errorf("doctor found %d project(s) whose history stayed under an old remote, or could not check them", max(1, len(notCarried)))
	}
	if len(hostProblems) > 0 {
		return fmt.Errorf("doctor found %d paired host(s) that don't know this host as a paired host", len(hostProblems))
	}
	if ledgerFailures > 0 {
		return fmt.Errorf("doctor found %d Claude config root(s) where the enabled ledger captures no terminal words, or could not check them", ledgerFailures)
	}
	return nil
}

func (a *App) isDaemonServiceLoaded() bool {
	return a.service().Loaded()
}

const silentHostAfter = 24 * time.Hour

func silentHostLine(host registry.SilentHost) string {
	since := "it was paired"
	if !host.LastContact.IsZero() {
		since = host.LastContact.Local().Format(time.DateTime)
	}
	shown := host.Sessions
	if len(shown) > 3 {
		shown = shown[:3]
	}
	names := strings.Join(shown, ", ")
	if more := len(host.Sessions) - len(shown); more > 0 {
		names += fmt.Sprintf(" and %d more", more)
	}
	return fmt.Sprintf("host %s has not answered since %s and still holds %d sessions (%s); a session that moved to another host meanwhile is reached only through it. Run agenthail hosts remove %s to release them if it is gone", host.Name, since, len(host.Sessions), names, host.Name)
}
