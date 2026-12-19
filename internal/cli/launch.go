package cli

import (
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"strings"
	"syscall"
	"time"

	"github.com/zm2231/agenthail/internal/codexconfig"
	"github.com/zm2231/agenthail/internal/codexforward"
	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/poll"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/codexsurface"
)

func (a *App) cmdLaunch(args []string) error {
	positional := stripFlags(args)
	if len(positional) > 1 {
		return fmt.Errorf("usage: agenthail launch [codex]")
	}
	target := "codex"
	if len(positional) > 0 {
		target = positional[0]
	}
	switch target {
	case "codex":
		return launchCodex(a.adapters().ForSurface(surface.KindCodex), a.attachCodexForward)
	case "claude":
		return fmt.Errorf("claude must be launched manually (open the app or visit claude.ai/code)")
	case "notion":
		return fmt.Errorf("notion must be launched manually (open app.notion.com in your browser and log in)")
	default:
		return fmt.Errorf("unknown surface '%s' (try: codex)", target)
	}
}

func launchCodex(codex surface.Surface, attachForward func(surface.Surface) *daemonapi.CodexDesktopForward) error {
	if codex == nil {
		return fmt.Errorf("Codex surface is unavailable")
	}
	if scoped, ok := codex.(interface{ DesktopScope() error }); ok {
		if err := scoped.DesktopScope(); err != nil {
			return err
		}
	}
	home := codexsurface.CodexHomeFromEnv()
	if adapter, ok := codex.(*codexsurface.Codex); ok {
		home = adapter.Home()
	}
	install := codexsurface.DetectCodexInstallation(home)
	exe := install.Desktop
	if exe == "" {
		message := fmt.Sprintf("Codex Desktop is not installed (tried %s)", strings.Join(codexsurface.CodexDesktopExecutables, ", "))
		if install.Daemon != "" {
			message += "; Agenthail creates and drives Codex conversations on Codex's app-server daemon without it"
		}
		return errors.New(message)
	}

	adapter, _ := codex.(*codexsurface.Codex)
	if codexsurface.RunningDesktopPID() > 0 {
		forward := attachForward(codex)
		if err := probeCodexDesktop(codex); err != nil {
			if adapter != nil && adapter.DesktopStranded() {
				return fmt.Errorf("Codex is open but has no app-server: it was opened with a shared address that did not answer, and it does not try again; quit Codex, then run 'agenthail launch codex'")
			}
			if forward != nil && forward.Forward.DesktopConnections > 0 {
				fmt.Println("Codex runs on Codex's shared app-server without its debugging port; Agenthail reaches its conversations")
				fmt.Println("For Codex's own windows and terminals, quit Codex, then run 'agenthail launch codex'")
				return nil
			}
			return fmt.Errorf("Codex is already open without Agenthail's Desktop bridge; quit Codex, then run 'agenthail launch codex'")
		}
		fmt.Println("Codex is ready for Agenthail")
		if reportCodexAppServer(codex) == surface.AppServerPrivate && adapter != nil && adapter.ServesDesktopForward() {
			if _, err := sharedDesktopURL(adapter); err == nil {
				fmt.Println("To put it on the shared app-server, quit Codex, then run 'agenthail launch codex'")
			}
		}
		return nil
	}

	url, shareErr := "", errors.New("Agenthail does not drive Codex Desktop from this Codex home")
	if adapter != nil && adapter.ServesDesktopForward() {
		url, shareErr = sharedDesktopURL(adapter)
	}
	if shareErr == nil {
		retireHandForwarder(home)
		fmt.Println("Opening Codex on Codex's shared app-server")
	} else {
		fmt.Printf("Opening Codex with its own app-server, because %s.\n", shareErr)
		fmt.Println("It keeps its in-thread app tools and workspace switching, but conversations Agenthail starts on Codex's app-server daemon don't stream live in the Codex window.")
	}
	cmd := exec.Command(exe, codexLaunchArgs()...)
	cmd.Env = codexDesktopEnv(home.ChildEnv(surface.AgentEnv(os.Environ())), url)
	cmd.Stdout = nil
	cmd.Stderr = nil
	cmd.Stdin = nil
	cmd.SysProcAttr = &syscall.SysProcAttr{Setsid: true}
	if err := cmd.Start(); err != nil {
		return fmt.Errorf("launch codex: %w", err)
	}
	cmd.Process.Release()
	fmt.Println("Waiting for Codex to connect")
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	if err := poll.Until(ctx, 200*time.Millisecond, func() (bool, error) {
		if err := probeCodexDesktop(codex); err == nil {
			return true, nil
		}
		return false, nil
	}); err != nil {
		return fmt.Errorf("Codex opened but its Desktop bridge did not become ready; run 'agenthail doctor' for details")
	}
	fmt.Println("Codex is ready for Agenthail")
	if reportCodexAppServer(codex) != surface.AppServerShared && url != "" {
		fmt.Println("Codex was given the shared app-server but did not report using it; run 'agenthail doctor' for details")
	}
	fmt.Println("Run 'agenthail doctor' to check every connection")
	return nil
}

const codexShareTimeout = 75 * time.Second

func sharedDesktopURL(adapter *codexsurface.Codex) (string, error) {
	ctx, cancel := context.WithTimeout(context.Background(), codexShareTimeout)
	defer cancel()
	return adapter.SharedDesktopURL(ctx)
}

func codexDesktopEnv(env []string, url string) []string {
	out := make([]string, 0, len(env)+1)
	for _, entry := range env {
		if !strings.HasPrefix(entry, codexforward.DesktopURLEnv+"=") {
			out = append(out, entry)
		}
	}
	if url != "" {
		out = append(out, codexforward.DesktopURLEnv+"="+url)
	}
	return out
}

// Removing the hand-made forwarder is safe here: no Codex Desktop is
// running, so none can be connected through it.
func retireHandForwarder(home codexsurface.CodexHome) {
	userHome, err := os.UserHomeDir()
	if err != nil {
		return
	}
	forwarder := codexforward.NewHandForwarder(userHome, home.State)
	if !forwarder.Present() {
		return
	}
	if err := forwarder.Remove(); err != nil {
		fmt.Printf("Could not remove the hand-made Codex forwarder: %s\n", err)
		return
	}
	fmt.Println("Removed the hand-made Codex forwarder; Agenthail's daemon serves Codex Desktop now")
}

func reportCodexAppServer(codex surface.Surface) surface.AppServerMode {
	provider, ok := codex.(interface {
		RuntimeStatus(context.Context) surface.RuntimeStatus
	})
	if !ok {
		return ""
	}
	ctx, cancel := context.WithTimeout(context.Background(), codexLaunchProbeTimeout)
	defer cancel()
	status := provider.RuntimeStatus(ctx)
	if status.AppServer == nil {
		return ""
	}
	switch status.AppServer.Mode {
	case surface.AppServerShared:
		fmt.Println("Codex runs on Codex's shared app-server: conversations Agenthail starts stream live in Codex, and its in-thread app tools and workspace switching are off")
	case surface.AppServerPrivate:
		fmt.Println("Codex runs its own app-server, separate from Codex's daemon")
	}
	return status.AppServer.Mode
}

const codexLaunchProbeTimeout = 5 * time.Second

func probeCodexAppServer(codex surface.Surface) error {
	ctx, cancel := context.WithTimeout(context.Background(), codexLaunchProbeTimeout)
	defer cancel()
	if checker, ok := codex.(surface.ReadinessChecker); ok {
		return checker.Ready(ctx)
	}
	_, err := codex.List(ctx)
	return err
}

func probeCodexDesktop(codex surface.Surface) error {
	ctx, cancel := context.WithTimeout(context.Background(), codexLaunchProbeTimeout)
	defer cancel()
	if checker, ok := codex.(interface{ DesktopReady(context.Context) error }); ok {
		return checker.DesktopReady(ctx)
	}
	return probeCodexAppServer(codex)
}

func codexLaunchArgs() []string {
	port := codexconfig.LaunchRemoteDebuggingPort()
	return []string{
		"--no-first-run",
		"--no-default-browser-check",
		"--remote-debugging-address=127.0.0.1",
		"--remote-debugging-port=" + port,
	}
}

func envOr(key, def string) string {
	if v := os.Getenv(key); v != "" {
		return v
	}
	return def
}

func truncate(s string, n int) string {
	if n <= 0 {
		return ""
	}
	runes := []rune(s)
	if len(runes) <= n {
		return s
	}
	if n == 1 {
		return "…"
	}
	return string(runes[:n-1]) + "…"
}

func messageText(text string) (string, error) {
	if text != "-" {
		return text, nil
	}
	data, err := io.ReadAll(os.Stdin)
	if err != nil {
		return "", fmt.Errorf("read stdin: %w", err)
	}
	return string(data), nil
}
