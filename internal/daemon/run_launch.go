package daemon

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"time"

	"github.com/zm2231/agenthail/internal/launch"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

const (
	launchMonitorEvery = 5 * time.Second
	launchPruneEvery   = time.Hour
	// launchKeepEnded is how long an ended launch stays listed with its log.
	launchKeepEnded   = 7 * 24 * time.Hour
	launchSetupTimout = 2 * time.Minute
)

// runRequest is one `agenthail run` call, from the CLI in the session's
// shell or from agenthail_run.
type runRequest struct {
	Op      string   `json:"op"`
	Name    string   `json:"name,omitempty"`
	Until   string   `json:"until,omitempty"`
	Argv    []string `json:"argv,omitempty"`
	Compose []string `json:"compose,omitempty"`
	Cwd     string   `json:"cwd,omitempty"`
	Env     []string `json:"env,omitempty"`
	Outputs []string `json:"outputs,omitempty"`
}

type runReply struct {
	Launch   *launchView       `json:"launch,omitempty"`
	Launches []launchView      `json:"launches,omitempty"`
	Env      map[string]string `json:"env,omitempty"`
}

var launchNamePattern = regexp.MustCompile(`^[a-z0-9][a-z0-9_-]{0,31}$`)

func launchesDir() (string, error) {
	home, err := os.UserHomeDir()
	if err != nil {
		return "", err
	}
	return filepath.Join(home, ".agenthail", "launches"), nil
}

func newLaunchID() (string, error) {
	raw := make([]byte, 6)
	if _, err := rand.Read(raw); err != nil {
		return "", err
	}
	return "run-" + hex.EncodeToString(raw), nil
}

// launchPortVariable is the variable a launch's port is given in, to it and
// to the session's later launches: AGENTHAIL_PORT_WEB for web.
func launchPortVariable(name string) string {
	return "AGENTHAIL_PORT_" + strings.ToUpper(strings.NewReplacer("-", "_").Replace(name))
}

func setEnv(env []string, name, value string) []string {
	out := slices.DeleteFunc(env, func(entry string) bool { return strings.HasPrefix(entry, name+"=") })
	return append(out, name+"="+value)
}

func (d *Daemon) agentRun(ctx context.Context, caller *mcpCaller, request runRequest) (runReply, error) {
	switch request.Op {
	case "start":
		return d.startLaunch(ctx, caller, request)
	case "stop":
		return d.stopLaunchByName(ctx, caller, request.Name)
	case "list":
		launches, err := d.Registry.SessionLaunches(caller.session.ID)
		if err != nil {
			return runReply{}, err
		}
		return runReply{Launches: newLaunchViews(launches)}, nil
	}
	return runReply{}, refuse("invalid", "op is start, stop or list.")
}

// A launch runs outside any sandbox and permission prompt the session has, so
// a session whose ceiling holds it to asking or to its sandbox cannot start one.
func launchScope(caller *mcpCaller, cwd string) (string, error) {
	ceiling, err := parseCeiling(caller.ceiling)
	if err != nil {
		return "", err
	}
	if ceiling.Permission != "" && rankOf(ceiling.Permission) < rankOf("auto") {
		return "", &mcpRefusal{Code: "exceeds_ceiling", Message: "agenthail run starts commands outside your permission prompts and sandbox; your ceiling (" + ceiling.Permission + ") does not allow that. Run the command in your own shell.", Detail: map[string]any{"axis": "permission", "action": "run"}}
	}
	if cwd == "" {
		cwd = caller.session.Cwd
	}
	if !filepath.IsAbs(cwd) {
		return "", refuse("invalid", "cwd must be an absolute path.")
	}
	cwd = filepath.Clean(cwd)
	if info, err := os.Stat(cwd); err != nil || !info.IsDir() {
		return "", refuse("invalid", cwd+" is not a folder.")
	}
	if len(ceiling.Roots) > 0 && !underRoot(cwd, ceiling.Roots) {
		return "", &mcpRefusal{Code: "exceeds_ceiling", Message: cwd + " is outside the folders you may work in.", Detail: map[string]any{"axis": "folder", "action": "run"}}
	}
	return cwd, nil
}

func (d *Daemon) startLaunch(ctx context.Context, caller *mcpCaller, request runRequest) (runReply, error) {
	compose := request.Compose != nil
	if compose == (len(request.Argv) > 0) {
		return runReply{}, refuse("invalid", "name a command after --, or compose up.")
	}
	until := request.Until
	if until == "" {
		until = registry.LaunchUntilSettled
	}
	if until != registry.LaunchUntilSettled && until != registry.LaunchUntilTurn {
		return runReply{}, refuse("invalid", "until is turn or settled.")
	}
	cwd, err := launchScope(caller, request.Cwd)
	if err != nil {
		return runReply{}, err
	}
	name := request.Name
	if name == "" {
		if compose {
			name = "compose"
		} else {
			name = strings.Trim(regexp.MustCompile(`[^a-z0-9_-]+`).ReplaceAllString(strings.ToLower(filepath.Base(request.Argv[0])), "-"), "-_")
		}
	}
	if !launchNamePattern.MatchString(name) {
		return runReply{}, refuse("invalid", "a launch name is up to 32 lowercase letters, digits, - and _, starting with a letter or digit.")
	}
	base := request.Env
	if base == nil {
		base = os.Environ()
	}
	env := surface.AgentEnv(base)
	env = setEnv(env, "AGENTHAIL_SESSION_ID", caller.session.ID)
	outputs := make([]string, 0, len(request.Outputs))
	for _, output := range request.Outputs {
		if !filepath.IsAbs(output) {
			output = filepath.Join(cwd, output)
		}
		outputs = append(outputs, filepath.Clean(output))
	}

	var composePlan *plannedCompose
	if compose {
		if composePlan, err = readComposePlan(ctx, caller.session.ID, name, cwd, request.Compose, env); err != nil {
			return runReply{}, err
		}
	}

	d.launchStart.Lock()
	defer d.launchStart.Unlock()
	if err := d.launchRefusedAt(caller.session.ID, cwd); err != nil {
		return runReply{}, err
	}
	existing, err := d.Registry.SessionLaunches(caller.session.ID)
	if err != nil {
		return runReply{}, err
	}
	for _, other := range existing {
		if other.State == registry.LaunchRunning || other.State == registry.LaunchKept {
			if other.Name == name {
				return runReply{}, refuse("conflict", fmt.Sprintf("%s is already %s; stop it first with agenthail run stop %s", name, other.State, name))
			}
			for _, port := range other.Ports {
				portName := other.Name
				if port.Name != other.Name {
					portName = other.Name + "_" + port.Name
				}
				env = setEnv(env, launchPortVariable(portName), strconv.Itoa(port.Port))
			}
		}
	}
	dropped, err := d.Registry.DropEndedLaunches(caller.session.ID, name, time.Now().Add(-launchKeepEnded))
	if err != nil {
		return runReply{}, err
	}
	removeLaunchFiles(dropped)
	dir, err := launchesDir()
	if err != nil {
		return runReply{}, err
	}
	id, err := newLaunchID()
	if err != nil {
		return runReply{}, err
	}
	marker, err := launch.NewMarker()
	if err != nil {
		return runReply{}, err
	}
	record := registry.Launch{ID: id, SessionID: caller.session.ID, Name: name, Cwd: cwd, State: registry.LaunchRunning, Lifetime: until, Marker: marker, OutputDirs: outputs, LogPath: filepath.Join(dir, id+".log"), StartedAt: time.Now()}
	if work, found, err := d.Registry.WorkContaining(cwd); err != nil {
		return runReply{}, err
	} else if found {
		record.WorktreePath = work.WorktreePath
	}
	held, err := d.Registry.HeldLaunchPorts()
	if err != nil {
		return runReply{}, err
	}
	shown := map[string]string{}
	if compose {
		record.Kind = registry.LaunchCompose
		if err := composePlan.finish(&record, held, dir); err != nil {
			return runReply{}, err
		}
		if len(record.Ports) > 0 {
			env = setEnv(env, "PORT", strconv.Itoa(record.Ports[0].Port))
		}
		for _, port := range record.Ports {
			env = setEnv(env, launchPortVariable(port.Name), strconv.Itoa(port.Port))
			shown[launchPortVariable(port.Name)] = strconv.Itoa(port.Port)
		}
	} else {
		record.Kind = registry.LaunchProcess
		ports, err := launch.AllocatePorts(held, 1)
		if err != nil {
			return runReply{}, refuse("unavailable", err.Error())
		}
		record.Ports = []registry.LaunchPort{{Name: name, Port: ports[0]}}
		record.Argv = request.Argv
		env = setEnv(env, "PORT", strconv.Itoa(ports[0]))
		env = setEnv(env, launchPortVariable(name), strconv.Itoa(ports[0]))
		shown["PORT"] = strconv.Itoa(ports[0])
		shown[launchPortVariable(name)] = strconv.Itoa(ports[0])
	}
	if _, err := launch.LookPath(record.Argv[0], env, cwd); err != nil {
		return runReply{}, refuse("invalid", err.Error())
	}
	if _, err := d.changeWork(func(r *registry.Registry) (bool, error) { return true, r.BeginLaunch(record) }); err != nil {
		return runReply{}, err
	}
	started, err := launch.Start(launch.Spec{Marker: marker, Argv: record.Argv, Cwd: cwd, Env: env, LogPath: record.LogPath})
	if err != nil {
		_, _ = d.changeWork(func(r *registry.Registry) (bool, error) {
			return r.EndLaunch(id, registry.LaunchExited, "did not start: "+err.Error(), time.Now())
		})
		return runReply{}, refuse("invalid", "start "+name+": "+err.Error())
	}
	record.PID, record.PGID, record.ProcessStart = started.Cmd.Process.Pid, started.Group.PGID, started.Group.Start
	if _, err := d.changeWork(func(r *registry.Registry) (bool, error) {
		return true, r.SetLaunchProcess(id, record.PID, record.PGID, record.ProcessStart)
	}); err != nil {
		d.log.Printf("record launch %s of %s: %s", id, d.resolveDisplay(caller.session.ID), err)
	}
	go d.reapLaunch(id, started.Cmd)
	d.wakeLaunchMonitor()
	view := newLaunchView(record)
	return runReply{Launch: &view, Env: shown}, nil
}

// launchRefusedAt runs under launchStart, which settling and cleanup also
// take to mark what they stop, so a launch either starts before they look
// and is stopped with the rest, or sees the work already settled here.
func (d *Daemon) launchRefusedAt(sessionID, cwd string) error {
	archived, err := d.Registry.SessionArchived(sessionID)
	if err != nil {
		return err
	}
	if archived {
		return refuse("invalid", "this session is archived; nothing it launches would be stopped.")
	}
	work, found, err := d.Registry.WorkContaining(cwd)
	if err != nil {
		return err
	}
	if found && work.State == registry.WorkSettled {
		return refuse("invalid", "the worktree "+work.WorktreePath+" has settled and is being cleaned up; launch from a folder outside it.")
	}
	return nil
}

type plannedCompose struct {
	compose launch.Compose
	plan    launch.Plan
	project string
	docker  string
}

// readComposePlan asks compose for the project before any lock is taken,
// since compose can take a while.
func readComposePlan(ctx context.Context, sessionID, name, cwd string, args, env []string) (*plannedCompose, error) {
	ctx, cancel := context.WithTimeout(ctx, launchSetupTimout)
	defer cancel()
	if err := launch.CheckComposeVersion(ctx, env, cwd); err != nil {
		return nil, refuse("unavailable", err.Error())
	}
	compose, err := launch.ParseCompose(args, cwd, env)
	if err != nil {
		return nil, refuse("invalid", err.Error())
	}
	project := launch.ProjectName(sessionID, name)
	plan, err := launch.ReadPlan(ctx, env, cwd, compose.Args(project, ""))
	if err != nil {
		return nil, refuse("invalid", err.Error())
	}
	program, err := launch.LookPath("docker", env, cwd)
	if err != nil {
		return nil, refuse("unavailable", err.Error())
	}
	return &plannedCompose{compose: compose, plan: plan, project: project, docker: program}, nil
}

func (p *plannedCompose) finish(record *registry.Launch, held map[int]bool, dir string) error {
	ports, err := launch.AllocatePorts(held, len(p.plan.Published))
	if err != nil {
		return refuse("unavailable", err.Error())
	}
	overridePath := ""
	if p.plan.HasOverride() {
		override, err := p.plan.Override(ports)
		if err != nil {
			return err
		}
		overridePath = filepath.Join(dir, record.ID+".compose.yml")
		if err := os.MkdirAll(dir, 0o700); err != nil {
			return err
		}
		if err := os.WriteFile(overridePath, []byte(override), 0o600); err != nil {
			return err
		}
	}
	for index, published := range p.plan.Published {
		record.Ports = append(record.Ports, registry.LaunchPort{Name: published.Service + "_" + strconv.Itoa(published.Target), Port: ports[index], Service: published.Service, Target: published.Target})
	}
	record.ComposeProject, record.Volumes = p.project, p.plan.Volumes
	record.ComposeArgs = p.compose.Args(p.project, overridePath)
	record.Argv = append(append(append([]string{p.docker, "compose"}, record.ComposeArgs...), "up"), p.compose.Up...)
	return nil
}

// reapLaunch waits on a launch this daemon started, so it never lingers as a
// zombie, and records how it exited. A launch that outlived an earlier daemon
// is not this one's child, and its exit code is never known.
func (d *Daemon) reapLaunch(id string, cmd *exec.Cmd) {
	err := cmd.Wait()
	code := 0
	if state := cmd.ProcessState; state != nil {
		code = state.ExitCode()
		if status, ok := state.Sys().(syscall.WaitStatus); ok && status.Signaled() {
			code = 128 + int(status.Signal())
		}
	} else if err != nil {
		code = -1
	}
	if _, err := d.changeWork(func(r *registry.Registry) (bool, error) { return true, r.SetLaunchExitCode(id, code) }); err != nil {
		d.log.Printf("record exit of launch %s: %s", id, err)
	}
	d.wakeLaunchMonitor()
}

func (d *Daemon) wakeLaunchMonitor() {
	select {
	case d.launchWake <- struct{}{}:
	default:
	}
}

func launchGroup(record registry.Launch) launch.Group {
	return launch.Group{Marker: record.Marker, PGID: record.PGID, Start: record.ProcessStart}
}

// runLaunchMonitor ends launches whose processes are gone, including those
// that ended while the daemon was down, and keeps each one's listening ports.
func (d *Daemon) runLaunchMonitor(ctx context.Context) {
	ticker := time.NewTicker(launchMonitorEvery)
	defer ticker.Stop()
	var pruned time.Time
	for {
		now := time.Now()
		d.checkLaunches()
		if now.Sub(pruned) >= launchPruneEvery {
			d.pruneLaunches(now)
			pruned = now
		}
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
		case <-d.launchWake:
		}
	}
}

func (d *Daemon) checkLaunches() {
	running, err := d.Registry.RunningLaunches()
	if err != nil {
		d.log.Printf("list running launches: %s", err)
		return
	}
	running = slices.DeleteFunc(running, func(record registry.Launch) bool {
		return record.Kind == registry.LaunchCompose || record.StopReason != "" || record.PGID == 0 && time.Since(record.StartedAt) < launchMonitorEvery
	})
	if len(running) == 0 {
		return
	}
	table, err := launch.Snapshot()
	if err != nil {
		d.log.Printf("read processes of launches: %s", err)
		return
	}
	for _, record := range running {
		processes, _ := launchGroup(record).Processes(table)
		pids := make(map[int]bool, len(processes))
		for _, process := range processes {
			pids[process.PID] = true
		}
		if len(pids) == 0 {
			if _, err := d.changeWork(func(r *registry.Registry) (bool, error) {
				return r.ExitLaunch(record.ID, time.Now())
			}); err != nil {
				d.log.Printf("end launch %s: %s", record.ID, err)
			}
			continue
		}
		ports, err := launch.ListeningPorts(record.Marker, pids)
		if err != nil {
			continue
		}
		if _, err := d.changeWork(func(r *registry.Registry) (bool, error) { return r.SetLaunchListening(record.ID, ports) }); err != nil {
			d.log.Printf("record ports of launch %s: %s", record.ID, err)
		}
	}
}

func (d *Daemon) pruneLaunches(now time.Time) {
	dropped, err := d.changeWorkLaunches(func(r *registry.Registry) ([]registry.Launch, error) {
		return r.DropEndedLaunches("", "", now.Add(-launchKeepEnded))
	})
	if err != nil {
		d.log.Printf("drop ended launches: %s", err)
		return
	}
	removeLaunchFiles(dropped)
}

func (d *Daemon) changeWorkLaunches(write func(*registry.Registry) ([]registry.Launch, error)) ([]registry.Launch, error) {
	var out []registry.Launch
	_, err := d.changeWork(func(r *registry.Registry) (bool, error) {
		var err error
		out, err = write(r)
		return len(out) > 0, err
	})
	return out, err
}

func removeLaunchFiles(launches []registry.Launch) {
	for _, record := range launches {
		_ = os.Remove(record.LogPath)
		if strings.HasSuffix(record.LogPath, ".log") {
			_ = os.Remove(strings.TrimSuffix(record.LogPath, ".log") + ".compose.yml")
		}
	}
}

// requestLaunchStop marks a session's launches with one of the lifetimes due
// to stop and wakes the sweep that stops them.
func (d *Daemon) requestLaunchStop(sessionID string, lifetimes []string, reason string, before time.Time) {
	d.launchStart.Lock()
	defer d.launchStart.Unlock()
	d.markLaunchStop(sessionID, lifetimes, reason, before)
}

// markLaunchStop is requestLaunchStop for a caller that holds launchStart.
func (d *Daemon) markLaunchStop(sessionID string, lifetimes []string, reason string, before time.Time) {
	marked := 0
	if _, err := d.changeWork(func(r *registry.Registry) (bool, error) {
		var err error
		marked, err = r.RequestLaunchStop(sessionID, lifetimes, reason, before)
		return marked > 0, err
	}); err != nil {
		d.log.Printf("stop launches of %s: %s", d.resolveDisplay(sessionID), err)
		return
	}
	if marked > 0 {
		d.wakeWorkClean()
	}
}

// stopRequestedLaunches stops, side by side, every launch a stop was asked
// of. It runs in the work cleanup loop, before worktrees are cleaned.
func (d *Daemon) stopRequestedLaunches(ctx context.Context) {
	due, err := d.Registry.LaunchesToStop()
	if err != nil {
		d.log.Printf("list launches to stop: %s", err)
		return
	}
	var wg sync.WaitGroup
	for _, record := range due {
		wg.Go(func() { d.stopLaunch(ctx, record) })
	}
	wg.Wait()
}

// stopLaunch stops a launch and records the outcome; the detail says what is
// left when something could not be stopped.
func (d *Daemon) stopLaunch(ctx context.Context, record registry.Launch) string {
	var left []string
	remaining, err := launchGroup(record).Stop(ctx, launch.StopGrace)
	if err != nil {
		left = append(left, fmt.Sprintf("%s: %s", record.Name, err))
	}
	if len(remaining) > 0 {
		pids := make([]string, len(remaining))
		for i, process := range remaining {
			pids[i] = strconv.Itoa(process.PID)
		}
		left = append(left, fmt.Sprintf("%s pid %s did not stop", record.Name, strings.Join(pids, ", ")))
	}
	if record.Kind == registry.LaunchCompose {
		downCtx, cancel := context.WithTimeout(ctx, launchSetupTimout)
		env := os.Environ()
		if len(record.Argv) > 0 && filepath.IsAbs(record.Argv[0]) {
			env = setEnv(env, "PATH", filepath.Dir(record.Argv[0])+string(os.PathListSeparator)+os.Getenv("PATH"))
		}
		leftover, err := launch.Down(downCtx, env, record.Cwd, record.ComposeProject, record.ComposeArgs)
		cancel()
		switch {
		case leftover != "":
			left = append(left, fmt.Sprintf("%s compose project %s left %s", record.Name, record.ComposeProject, leftover))
		case err != nil:
			left = append(left, fmt.Sprintf("%s compose project %s: %s", record.Name, record.ComposeProject, err))
		}
	}
	state, detail := registry.LaunchStopped, ""
	if len(left) > 0 {
		state, detail = registry.LaunchKept, strings.Join(left, "; ")
	}
	if _, err := d.changeWork(func(r *registry.Registry) (bool, error) { return r.EndLaunch(record.ID, state, detail, time.Now()) }); err != nil {
		d.log.Printf("record stop of launch %s: %s", record.ID, err)
	}
	return detail
}

func (d *Daemon) stopLaunchByName(ctx context.Context, caller *mcpCaller, name string) (runReply, error) {
	launches, err := d.Registry.SessionLaunches(caller.session.ID)
	if err != nil {
		return runReply{}, err
	}
	index := slices.IndexFunc(launches, func(record registry.Launch) bool {
		return record.Name == name && (record.State == registry.LaunchRunning || record.State == registry.LaunchKept)
	})
	if index < 0 {
		return runReply{}, refuse("not_found", "no running launch named "+name+"; agenthail run list shows yours.")
	}
	record := launches[index]
	if _, err := d.changeWork(func(r *registry.Registry) (bool, error) {
		return true, r.AskLaunchStop(record.ID, registry.LaunchStopAsked)
	}); err != nil {
		return runReply{}, err
	}
	d.stopLaunch(ctx, record)
	record, _, err = d.Registry.Launch(record.ID)
	if err != nil {
		return runReply{}, err
	}
	view := newLaunchView(record)
	return runReply{Launch: &view}, nil
}

// markWorkLaunches marks the worktree's launches due to stop under
// launchStart. The work has settled by then, so a start that comes after is
// refused, and one that came before is among them.
func (d *Daemon) markWorkLaunches(record registry.WorkRecord) ([]registry.Launch, error) {
	d.launchStart.Lock()
	defer d.launchStart.Unlock()
	launches, err := d.Registry.LaunchesOfWork(record.SessionID, record.WorktreePath)
	if err != nil {
		return nil, err
	}
	for _, launched := range launches {
		if launched.StopReason == "" {
			if _, err := d.changeWork(func(r *registry.Registry) (bool, error) {
				return true, r.AskLaunchStop(launched.ID, registry.LaunchStopSettled)
			}); err != nil {
				return nil, err
			}
		}
	}
	return launches, nil
}

// stopWorkLaunches stops what was launched for a worktree before it is
// removed; the details say what could not be stopped.
func (d *Daemon) stopWorkLaunches(ctx context.Context, record registry.WorkRecord) []string {
	launches, err := d.markWorkLaunches(record)
	if err != nil {
		return []string{"launches: " + err.Error()}
	}
	details := make([]string, len(launches))
	var wg sync.WaitGroup
	for index, launched := range launches {
		wg.Go(func() { details[index] = d.stopLaunch(ctx, launched) })
	}
	wg.Wait()
	return slices.DeleteFunc(details, func(detail string) bool { return detail == "" })
}

// turnLaunchCutoff is the latest start a launch for a completed turn can
// have. Codex states a completion in whole seconds, so a launch from late in
// that second still counts; one from the next turn starts after a model call.
func turnLaunchCutoff(completedAt time.Time) time.Time {
	if completedAt.IsZero() {
		return time.Now()
	}
	return completedAt.Add(time.Second)
}
