package codexforward

import (
	"context"
	"fmt"
	"strings"
	"sync"
	"time"
)

const DesktopURLEnv = "CODEX_APP_SERVER_WS_URL"

// DesktopEnv is the URL in the person's launchd session, which every app
// launch inherits: Dock, Spotlight, login items and an updater's relaunch.
type DesktopEnv struct {
	launchctl func(args ...string) (string, error)
}

func NewDesktopEnv() DesktopEnv { return DesktopEnv{launchctl: runLaunchctl} }

func (e DesktopEnv) Current() string {
	value, err := e.launchctl("getenv", DesktopURLEnv)
	if err != nil {
		return ""
	}
	return strings.TrimSpace(value)
}

func (e DesktopEnv) Set(url string) error {
	if e.Current() == url {
		return nil
	}
	if output, err := e.launchctl("setenv", DesktopURLEnv, url); err != nil {
		return fmt.Errorf("launchctl setenv %s: %w (%s)", DesktopURLEnv, err, strings.TrimSpace(output))
	}
	return nil
}

func (e DesktopEnv) Unset() error {
	if e.Current() == "" {
		return nil
	}
	if output, err := e.launchctl("unsetenv", DesktopURLEnv); err != nil {
		return fmt.Errorf("launchctl unsetenv %s: %w (%s)", DesktopURLEnv, err, strings.TrimSpace(output))
	}
	return nil
}

// EnvKeeper holds the launchd URL to the forward while Codex Desktop can
// use it, and takes it out when the daemon stops: Codex Desktop tries the
// URL only at launch, so one opened while nothing answers is left with no
// app-server, while one opened without the URL runs its own.
type EnvKeeper struct {
	forward  *Forward
	env      DesktopEnv
	gate     func(context.Context) error
	interval time.Duration
	logf     func(string, ...any)

	mu      sync.Mutex
	set     bool
	problem string
}

func NewEnvKeeper(forward *Forward, env DesktopEnv, gate func(context.Context) error, interval time.Duration, logf func(string, ...any)) *EnvKeeper {
	return &EnvKeeper{forward: forward, env: env, gate: gate, interval: interval, logf: logf}
}

type EnvStatus struct {
	Set     bool   `json:"set"`
	Problem string `json:"problem,omitempty"`
}

func (k *EnvKeeper) Status() EnvStatus {
	k.mu.Lock()
	defer k.mu.Unlock()
	return EnvStatus{Set: k.set, Problem: k.problem}
}

func (k *EnvKeeper) Run(ctx context.Context) {
	ticker := time.NewTicker(k.interval)
	defer ticker.Stop()
	for {
		k.sync(ctx)
		select {
		case <-ctx.Done():
			k.release()
			return
		case <-ticker.C:
		case <-k.forward.Changes():
		}
	}
}

var releaseWait = 2 * time.Second

// release clears the URL as the daemon stops, with a single unsetenv; it is
// harmless when the URL is absent. Shutdown waits for it at most releaseWait.
func (k *EnvKeeper) release() {
	k.mu.Lock()
	k.set, k.problem = false, "Agenthail's daemon is stopped"
	k.mu.Unlock()
	cleared := make(chan error, 1)
	go func() {
		output, err := k.env.launchctl("unsetenv", DesktopURLEnv)
		if err != nil {
			err = fmt.Errorf("launchctl unsetenv %s: %w (%s)", DesktopURLEnv, err, strings.TrimSpace(output))
		}
		cleared <- err
	}()
	select {
	case err := <-cleared:
		if err != nil {
			k.logf("codex desktop forward: %s", err)
			return
		}
		k.logf("codex desktop forward: new Codex Desktop launches run their own app-server until the daemon is back")
	case <-time.After(releaseWait):
		k.logf("codex desktop forward: launchctl unsetenv %s did not finish in %s; a Codex Desktop opened now may find no app-server", DesktopURLEnv, releaseWait)
	}
}

func (k *EnvKeeper) sync(ctx context.Context) {
	if ctx.Err() != nil {
		return
	}
	status := k.forward.Status()
	problem := ""
	switch {
	case !status.Serving && status.Problem == "":
		return
	case !status.Serving:
		problem = "Agenthail's forward to Codex's app-server is not serving: " + status.Problem
	default:
		finished, err := k.checkGate(ctx)
		if !finished {
			return
		}
		if err != nil {
			problem = err.Error()
		}
	}
	var err error
	if problem == "" {
		err = k.env.Set(status.URL)
	} else {
		err = k.env.Unset()
	}
	set := problem == "" && err == nil
	if err != nil && problem == "" {
		problem = err.Error()
	}
	k.mu.Lock()
	changed := k.set != set || k.problem != problem
	k.set, k.problem = set, problem
	k.mu.Unlock()
	switch {
	case err != nil:
		k.logf("codex desktop forward: %s", err)
	case changed && set:
		k.logf("codex desktop forward: new Codex Desktop launches use Codex's shared app-server")
	case changed:
		k.logf("codex desktop forward: new Codex Desktop launches run their own app-server: %s", problem)
	}
}

// checkGate gives up waiting when ctx ends; the gate may be starting Codex's
// daemon, which runs to its own deadline.
func (k *EnvKeeper) checkGate(ctx context.Context) (bool, error) {
	result := make(chan error, 1)
	go func() {
		gateCtx, cancel := context.WithTimeout(context.WithoutCancel(ctx), ensureTimeout)
		defer cancel()
		result <- k.gate(gateCtx)
	}()
	select {
	case <-ctx.Done():
		return false, nil
	case err := <-result:
		return ctx.Err() == nil, err
	}
}
