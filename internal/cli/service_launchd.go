package cli

import (
	"context"
	"fmt"
	"html"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/daemonctl"
	"github.com/zm2231/agenthail/internal/poll"
	"howett.net/plist"
)

const (
	daemonLaunchdLabel         = "com.agenthail.daemon"
	homebrewDaemonLaunchdLabel = "homebrew.mxcl.agenthail"
)

type launchdService struct{}

func (launchdService) Name() string { return "launchd" }

func (launchdService) Loaded() bool {
	return daemonServiceLoaded() || homebrewDaemonServiceLoaded()
}

func (launchdService) Check() error          { return nil }
func (launchdService) Supervises() bool      { return true }
func (launchdService) StatusLines() []string { return nil }
func (launchdService) Problems() []serviceProblem {
	return packageProblems(packageInstall{daemon: packagedDaemon, bare: packageBareDaemon, launcher: packageLauncher, launchAgent: daemonServicePath()})
}

// The package installs the daemon as the main executable of the Agenthail
// Daemon bundle, which holds its privacy grants. Earlier packages installed a
// bare executable that the launcher and the LaunchAgent ran.
const (
	packageRoot       = "/Library/Application Support/Agenthail"
	bundledDaemon     = "Agenthail Daemon.app/Contents/MacOS/agenthail"
	packagedDaemon    = packageRoot + "/" + bundledDaemon
	packageBareDaemon = packageRoot + "/agenthail"
	packageLauncher   = "/usr/local/bin/agenthail"
)

type packageInstall struct {
	daemon, bare, launcher, launchAgent string
}

// packageProblems finds what an interrupted package install left pointing at
// the bare executable, which has no privacy grants of its own.
func packageProblems(install packageInstall) []serviceProblem {
	if _, err := os.Stat(install.daemon); err != nil {
		return nil
	}
	var problems []serviceProblem
	if data, err := os.ReadFile(install.launchAgent); err == nil {
		var agent struct {
			ProgramArguments []string `plist:"ProgramArguments"`
		}
		if _, err := plist.Unmarshal(data, &agent); err == nil && len(agent.ProgramArguments) > 0 && agent.ProgramArguments[0] != install.daemon {
			problems = append(problems, serviceProblem{
				Problem: "stale_launch_agent",
				Detail:  fmt.Sprintf("%s runs %s rather than %s, so the agents the daemon starts lack its privacy grants", install.launchAgent, agent.ProgramArguments[0], install.daemon),
				Fix:     "agenthail daemon install",
			})
		}
	}
	if data, err := os.ReadFile(install.launcher); err == nil && !strings.Contains(string(data), bundledDaemon) {
		problems = append(problems, serviceProblem{
			Problem: "stale_launcher",
			Detail:  fmt.Sprintf("%s does not run %s", install.launcher, install.daemon),
			Fix:     "install the Agenthail package again",
		})
	}
	if _, err := os.Stat(install.bare); err == nil {
		problems = append(problems, serviceProblem{
			Problem: "stale_daemon_executable",
			Detail:  fmt.Sprintf("an earlier package's daemon executable is still at %s", install.bare),
			Fix:     fmt.Sprintf("sudo rm %q, then agenthail daemon install", install.bare),
		})
	}
	return problems
}

func (s launchdService) Start() error {
	if homebrewDaemonManaged() {
		return fmt.Errorf("daemon is managed by Homebrew; use 'brew services start agenthail'")
	}
	if started, err := s.StartInstalled(); started || err != nil {
		return err
	}
	return startUnsupervisedDaemon()
}

// An interrupted package install leaves the LaunchAgent unloaded, and only launchd starts the daemon with the bundle's privacy grants.
func (launchdService) StartInstalled() (bool, error) {
	if _, running := daemonctl.IsRunning(); running || launchdLabelLoaded(daemonLaunchdLabel) {
		return false, nil
	}
	path := daemonServicePath()
	data, err := os.ReadFile(path)
	if err != nil {
		return false, nil
	}
	var agent struct {
		ProgramArguments []string `plist:"ProgramArguments"`
	}
	if _, err := plist.Unmarshal(data, &agent); err != nil || len(agent.ProgramArguments) == 0 || agent.ProgramArguments[0] != packagedDaemon {
		return false, nil
	}
	if _, err := os.Stat(packagedDaemon); err != nil {
		return false, nil
	}
	if output, err := exec.Command("launchctl", "bootstrap", fmt.Sprintf("gui/%d", os.Getuid()), path).CombinedOutput(); err != nil {
		return true, fmt.Errorf("load the Agenthail launchd service: %w (%s)", err, strings.TrimSpace(string(output)))
	}
	pid, err := launchdDaemonStart(daemonLaunchdLabel, 0).wait()
	if err != nil {
		return true, fmt.Errorf("launchd service loaded but %w", err)
	}
	fmt.Fprintf(os.Stderr, "started the Agenthail launchd service (pid %d)\n", pid)
	return true, nil
}

func (launchdService) Stop() error {
	if homebrewDaemonManaged() {
		return fmt.Errorf("daemon is managed by Homebrew; use 'brew services stop agenthail'")
	}
	pid, ok := daemonctl.IsRunning()
	if !ok {
		fmt.Println("daemon not running")
		return nil
	}
	if job, loaded := launchdServiceJob(daemonLaunchdLabel); loaded && job.pid == pid {
		return fmt.Errorf("daemon is supervised by launchd; use 'agenthail daemon uninstall' to stop and remove the service")
	}
	if err := daemonctl.Stop(); err != nil {
		return err
	}
	fmt.Printf("daemon stopped (was pid %d)\n", pid)
	return nil
}

func (s launchdService) Restart() error {
	if homebrewDaemonServiceLoaded() {
		return restartLaunchdDaemon(homebrewDaemonLaunchdLabel)
	}
	if homebrewDaemonManaged() {
		return fmt.Errorf("daemon is managed by Homebrew; use 'brew services start agenthail'")
	}
	if daemonServiceLoaded() {
		return restartLaunchdDaemon(daemonLaunchdLabel)
	}
	if _, running := daemonctl.IsRunning(); running {
		if err := daemonctl.Stop(); err != nil {
			return err
		}
	}
	return s.Start()
}

// daemonServicePlist runs the daemon at the Standard launchd process type.
// Background makes macOS throttle the API server whenever the Mac is busy.
// AbandonProcessGroup keeps launchd from killing what the daemon started, the
// Claude host and its sessions, when the daemon exits or restarts.
func daemonServicePlist(exe, envXML, logPath string) string {
	return fmt.Sprintf(`<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>%s</string>
  <key>ProgramArguments</key><array><string>%s</string><string>daemon-run</string></array>
  <key>EnvironmentVariables</key><dict>
%s  </dict>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>ProcessType</key><string>Standard</string>
  <key>AbandonProcessGroup</key><true/>
  <key>StandardOutPath</key><string>%s</string>
  <key>StandardErrorPath</key><string>%s</string>
</dict></plist>
`, daemonLaunchdLabel, html.EscapeString(exe), envXML, html.EscapeString(logPath), html.EscapeString(logPath))
}

func daemonServicePath() string {
	return launchAgentPath(daemonLaunchdLabel)
}

func launchAgentPath(label string) string {
	home, _ := os.UserHomeDir()
	return filepath.Join(home, "Library", "LaunchAgents", label+".plist")
}

func (launchdService) Install() error {
	if homebrewDaemonManaged() {
		return fmt.Errorf("daemon is managed by Homebrew; use 'brew services restart agenthail'")
	}
	for _, label := range []string{daemonLaunchdLabel, homebrewDaemonLaunchdLabel} {
		if err := refuseOtherHomesService(label, "install a second Agenthail service"); err != nil {
			return err
		}
	}
	domain := fmt.Sprintf("gui/%d", os.Getuid())
	_ = exec.Command("launchctl", "bootout", domain+"/"+daemonLaunchdLabel).Run()
	// bootout returning does not mean launchd has released the label yet. Wait
	// for that state before replacing the plist; otherwise an upgrade can race
	// bootstrap and fail with a transient EIO.
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	_ = poll.Until(ctx, 100*time.Millisecond, func() (bool, error) {
		return !launchdLabelLoaded(daemonLaunchdLabel), nil
	})
	if _, running := daemonctl.IsRunning(); running {
		if err := daemonctl.Stop(); err != nil {
			return fmt.Errorf("stop existing daemon: %w", err)
		}
	}
	exe, err := os.Executable()
	if err != nil {
		return fmt.Errorf("locate agenthail binary: %w", err)
	}
	logPath := daemonctl.LogFilePath()
	if err := rotateLogFile(logPath, daemonLogMaxBytes); err != nil {
		return fmt.Errorf("rotate daemon log: %w", err)
	}
	environment := serviceEnvironment()
	var envXML strings.Builder
	for _, key := range serviceEnvironmentKeys {
		if environment[key] != "" {
			fmt.Fprintf(&envXML, "    <key>%s</key><string>%s</string>\n", key, html.EscapeString(environment[key]))
		}
	}
	plist := daemonServicePlist(exe, envXML.String(), logPath)
	path := daemonServicePath()
	if err := os.MkdirAll(filepath.Dir(path), 0700); err != nil {
		return err
	}
	if err := os.WriteFile(path, []byte(plist), 0600); err != nil {
		return fmt.Errorf("write launchd service: %w", err)
	}
	// launchd can transiently report EIO immediately after a matching service is
	// booted out. Retry after a real release window so an upgrade cannot fail
	// after its new payload has already been staged.
	if output, err := exec.Command("launchctl", "bootstrap", domain, path).CombinedOutput(); err != nil {
		time.Sleep(time.Second)
		if retryOutput, retryErr := exec.Command("launchctl", "bootstrap", domain, path).CombinedOutput(); retryErr != nil {
			return fmt.Errorf("bootstrap launchd service: %w (%s; retry: %s)", retryErr, strings.TrimSpace(string(output)), strings.TrimSpace(string(retryOutput)))
		}
	}
	// RunAtLoad starts the daemon as bootstrap loads it. A kickstart here races
	// that launch: launchd can abandon the half-started instance, which then runs
	// unsupervised while launchd's own copy exits on the daemon lock.
	pid, err := launchdDaemonStart(daemonLaunchdLabel, 0).wait()
	if err != nil {
		return fmt.Errorf("launchd service loaded but %w", err)
	}
	fmt.Printf("installed and started launchd service %s (pid %d)\n", daemonLaunchdLabel, pid)
	printCodexSetupNote()
	return nil
}

func (launchdService) Uninstall() error {
	if homebrewDaemonManaged() {
		return fmt.Errorf("daemon is managed by Homebrew; use 'brew services stop agenthail'")
	}
	if err := refuseOtherHomesService(daemonLaunchdLabel, "uninstall it"); err != nil {
		return err
	}
	domain := fmt.Sprintf("gui/%d", os.Getuid())
	_ = exec.Command("launchctl", "bootout", domain+"/"+daemonLaunchdLabel).Run()
	if err := os.Remove(daemonServicePath()); err != nil && !os.IsNotExist(err) {
		return err
	}
	fmt.Printf("uninstalled launchd service %s\n", daemonLaunchdLabel)
	return nil
}

func restartLaunchdDaemon(label string) error {
	before, _ := daemonctl.IsRunning()
	target := fmt.Sprintf("gui/%d/%s", os.Getuid(), label)
	if output, err := exec.Command("launchctl", "kickstart", "-k", target).CombinedOutput(); err != nil {
		return fmt.Errorf("restart launchd service: %w (%s)", err, strings.TrimSpace(string(output)))
	}
	pid, err := launchdDaemonStart(label, before).wait()
	if err != nil {
		return fmt.Errorf("launchd restarted the service but %w", err)
	}
	fmt.Printf("daemon restarted (pid %d)\n", pid)
	return nil
}

func daemonServiceLoaded() bool {
	_, loaded := launchdServiceJob(daemonLaunchdLabel)
	return loaded
}

// launchdJob is a job loaded in this user's launchd domain. Labels are per
// user, not per HOME, so the job may run the daemon of another HOME.
type launchdJob struct {
	path string
	pid  int
}

func printLaunchdJob(label string) (launchdJob, bool) {
	target := fmt.Sprintf("gui/%d/%s", os.Getuid(), label)
	output, err := exec.Command("launchctl", "print", target).Output()
	if err != nil {
		return launchdJob{}, false
	}
	return parseLaunchdJob(string(output)), true
}

func launchdLabelLoaded(label string) bool {
	_, loaded := printLaunchdJob(label)
	return loaded
}

// launchdServiceJob reports label's job only when it was loaded from this
// HOME's LaunchAgents, so a command run with another HOME manages that HOME's
// unsupervised daemon and leaves the service alone.
func launchdServiceJob(label string) (launchdJob, bool) {
	job, loaded := printLaunchdJob(label)
	if !loaded || !job.belongsToThisHome(label) {
		return launchdJob{}, false
	}
	return job, true
}

func (job launchdJob) belongsToThisHome(label string) bool {
	return job.path == "" || samePath(job.path, launchAgentPath(label))
}

// refuseOtherHomesService refuses action while another HOME's job holds label;
// launchd holds one job per label for the user.
func refuseOtherHomesService(label, action string) error {
	job, loaded := printLaunchdJob(label)
	if !loaded || job.belongsToThisHome(label) {
		return nil
	}
	return fmt.Errorf("launchd service %s runs the daemon from %s, not this HOME's %s; refusing to %s", label, job.path, launchAgentPath(label), action)
}

func samePath(a, b string) bool {
	if filepath.Clean(a) == filepath.Clean(b) {
		return true
	}
	resolvedA, errA := filepath.EvalSymlinks(a)
	resolvedB, errB := filepath.EvalSymlinks(b)
	return errA == nil && errB == nil && resolvedA == resolvedB
}

// parseLaunchdJob reads the job's own fields, which launchctl print indents by
// one tab; nested sections such as endpoints have their own path and pid.
func parseLaunchdJob(output string) launchdJob {
	var job launchdJob
	for _, line := range strings.Split(output, "\n") {
		if !strings.HasPrefix(line, "\t") || strings.HasPrefix(line, "\t\t") {
			continue
		}
		line = strings.TrimSpace(line)
		if value, ok := strings.CutPrefix(line, "path = "); ok && job.path == "" {
			job.path = strings.TrimSpace(value)
		}
		if value, ok := strings.CutPrefix(line, "pid = "); ok && job.pid == 0 {
			if pid, err := strconv.Atoi(strings.TrimSpace(value)); err == nil && pid > 0 {
				job.pid = pid
			}
		}
	}
	return job
}

func homebrewDaemonServiceLoaded() bool {
	_, loaded := launchdServiceJob(homebrewDaemonLaunchdLabel)
	return loaded
}

func homebrewDaemonManaged() bool {
	if homebrewDaemonServiceLoaded() {
		return true
	}
	exe, err := os.Executable()
	if err != nil {
		return false
	}
	return homebrewManagedExecutable(exe)
}

func homebrewManagedExecutable(exe string) bool {
	return strings.Contains(filepath.Clean(exe), string(filepath.Separator)+"Cellar"+string(filepath.Separator)+"agenthail"+string(filepath.Separator))
}
