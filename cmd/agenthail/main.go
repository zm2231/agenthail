package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"time"

	"github.com/zm2231/agenthail/internal/acphost"
	"github.com/zm2231/agenthail/internal/agentinbox"
	"github.com/zm2231/agenthail/internal/buildtrack"
	"github.com/zm2231/agenthail/internal/bundleswap"
	"github.com/zm2231/agenthail/internal/claudepeer"
	"github.com/zm2231/agenthail/internal/cli"
	"github.com/zm2231/agenthail/internal/codexconfig"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface/acpsurface"
	"github.com/zm2231/agenthail/internal/surface/claudesurface"
	"github.com/zm2231/agenthail/internal/surface/codexsurface"
	"github.com/zm2231/agenthail/internal/surface/notionsurface"
)

var (
	version  = "dev"
	revision = "unknown"
	builtAt  = ""
)

var launched = time.Now()

func main() {
	if filepath.Base(os.Args[0]) == buildtrack.WrapperName {
		home, _ := os.UserHomeDir()
		fmt.Fprintln(os.Stderr, buildtrack.RunWrapper(home, os.Args[1:]))
		os.Exit(1)
	}
	if len(os.Args) == 4 && os.Args[1] == "package-swap-bundle" {
		if err := bundleswap.Swap(os.Args[2], os.Args[3]); err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		return
	}
	if err := registry.RefuseSudoHome(); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	if len(os.Args) == 3 && (os.Args[1] == "claude-peer-worker" || os.Args[1] == "claude-peer-relay") {
		var config claudepeer.Config
		if err := json.NewDecoder(os.Stdin).Decode(&config); err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		if config.ProcessToken == "" || os.Args[2] != config.ProcessToken {
			fmt.Fprintln(os.Stderr, "Claude peer worker launch token mismatch")
			os.Exit(1)
		}
		if os.Args[1] == "claude-peer-relay" {
			config.ReplyRelay = true
		}
		if err := claudepeer.RunWorker(context.Background(), config, os.Stdin, os.Stdout); err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		return
	}
	home, _ := os.UserHomeDir()
	if len(os.Args) == 2 && os.Args[1] == "acp-host" {
		if err := acphost.Run(home, version+"+"+revision); err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		return
	}
	app := &cli.App{
		OpenRegistry: func(ctx context.Context) (*registry.Registry, error) {
			return registry.OpenDefault(ctx, mayUpgradeRegistry(version))
		},
		OpenCurrentRegistry: func(context.Context) (*registry.Registry, error) { return registry.OpenCurrent("") },
		DefaultTimeout:      cli.DefaultCommandTimeout,
		Version:             version,
		Revision:            revision,
		BuiltAt:             builtAt,
		RunDaemon:           runDaemon,
	}

	helpers := sidecarAvailable(runtime.GOOS, os.Getenv("AGENTHAIL_SIDECAR"))
	claude := claudesurface.NewClaude(app, home)
	if !helpers {
		claude.DisableRemoteControl()
	}
	codex := codexsurface.NewCodex(codexconfig.RemoteDebuggingPort())
	app.Surfaces = []cli.SurfaceEntry{
		{Name: "claude", Surface: claude},
		{Name: "codex", Surface: codex},
		{Name: "agent", Surface: agentinbox.New(app.OpenedRegistry)},
	}
	agents, _ := acphost.LoadAgents(home)
	for _, agent := range agents {
		app.Surfaces = append(app.Surfaces, cli.SurfaceEntry{Name: agent.ID, Surface: acpsurface.New(home, agent)})
	}
	if helpers {
		app.Surfaces = append(app.Surfaces, cli.SurfaceEntry{Name: "notion", Surface: notionsurface.NewNotion(
			app,
			envOr("AGENTHAIL_NOTION_SPACE", ""),
			envOr("AGENTHAIL_NOTION_USER", ""),
		)})
	}

	err := app.Run(os.Args[1:])
	app.Close()
	if len(os.Args) == 2 && os.Args[1] == "daemon-run" {
		fmt.Fprintf(os.Stderr, "[daemon] exiting at %s\n", time.Now().Format("2006/01/02 15:04:05.000"))
	}
	var code cli.ExitCode
	if errors.As(err, &code) {
		os.Exit(int(code))
	}
	if err != nil {
		fmt.Fprintf(os.Stderr, "error: %s\n", err)
		os.Exit(1)
	}
}

// sidecarAvailable reports whether this install has the sidecar that Notion
// and Claude Remote Control talk through. The Mac package ships it; the Linux
// archive does not, so off macOS it is present only when AGENTHAIL_SIDECAR
// names one.
func sidecarAvailable(goos, sidecar string) bool {
	return goos == "darwin" || sidecar != ""
}

// mayUpgradeRegistry is whether this build migrates the registry in the
// user's home: a release build does, a development build only when asked, so
// running one from a checkout cannot leave the installed agenthail a schema it
// refuses.
func mayUpgradeRegistry(version string) bool {
	return version != "dev" || os.Getenv("AGENTHAIL_ALLOW_DEV_MIGRATION") == "1"
}

func envOr(key, def string) string {
	if v := os.Getenv(key); v != "" {
		return v
	}
	return def
}
