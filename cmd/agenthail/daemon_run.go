package main

import (
	"log"
	"os"
	"path/filepath"
	"time"

	"github.com/zm2231/agenthail/internal/acphost"
	"github.com/zm2231/agenthail/internal/browserhost"
	"github.com/zm2231/agenthail/internal/buildtrack"
	"github.com/zm2231/agenthail/internal/claudehost"
	"github.com/zm2231/agenthail/internal/cli"
	"github.com/zm2231/agenthail/internal/daemon"
	"github.com/zm2231/agenthail/internal/dashconfig"
	"github.com/zm2231/agenthail/internal/nodehost"
	"github.com/zm2231/agenthail/internal/simhost"
	"github.com/zm2231/agenthail/internal/surface/claudesurface"
)

func runDaemon(run cli.DaemonRun) error {
	listener, err := dashconfig.InheritedListener()
	if err != nil {
		return err
	}
	d := daemon.New(run.Registry, run.Surfaces)
	if listener != nil {
		d.SetDashboardListener(listener)
	}
	d.SetStartup(launched, run.Began, time.Since(run.Began))
	home, err := os.UserHomeDir()
	if err != nil {
		return err
	}
	d.SetBuild(run.Build)
	if executable, err := os.Executable(); err != nil {
		log.Printf("rust build tracking: %s", err)
	} else if err := buildtrack.Install(home, executable); err != nil {
		log.Printf("rust build tracking: %s", err)
	}
	d.SetClaudeHost(&claudehost.Manager{Home: home, Launch: func() (claudehost.Launch, error) {
		return claudesurface.ClaudeHostLaunch(home, run.HostVersion)
	}})
	d.SetACPHost(&acphost.Manager{Home: home, Version: run.HostVersion, Binary: os.Executable, Env: os.Environ()})
	d.SetBrowserHost(&browserhost.Manager{Home: home, Launch: func() (browserhost.Launch, error) {
		return browserhost.InstalledLaunch(run.HostVersion)
	}})
	d.SetSimulatorHost(simhost.New(simhost.Config{OutRoot: filepath.Join(home, ".agenthail", "simulator", "out")}))
	d.SetExtensionHost(home, func() (nodehost.Launch, error) {
		return nodehost.InstalledLaunch("extension host", "extension-host", "AGENTHAIL_EXTENSION_HOST", run.HostVersion)
	})
	return d.RunWithSignal()
}
