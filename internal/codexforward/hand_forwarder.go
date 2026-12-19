package codexforward

import (
	"bufio"
	"context"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"time"
)

// HandForwarder is the launchd agent set up by hand to forward Codex Desktop
// to the daemon socket before Agenthail's daemon served the forward.
type HandForwarder struct {
	UserHome       string
	AgenthailState string
	launchctl      func(args ...string) (string, error)
}

const handForwarderLabel = "dev.agenthail.codex-ws-forward"

func NewHandForwarder(userHome, agenthailState string) HandForwarder {
	return HandForwarder{UserHome: userHome, AgenthailState: agenthailState, launchctl: runLaunchctl}
}

var launchctlTimeout = 10 * time.Second

func runLaunchctl(args ...string) (string, error) {
	ctx, cancel := context.WithTimeout(context.Background(), launchctlTimeout)
	defer cancel()
	output, err := exec.CommandContext(ctx, "launchctl", args...).CombinedOutput()
	if ctx.Err() != nil {
		return string(output), fmt.Errorf("launchctl %s did not finish in %s", strings.Join(args, " "), launchctlTimeout)
	}
	return string(output), err
}

func (h HandForwarder) service() string {
	return "gui/" + strconv.Itoa(os.Getuid()) + "/" + handForwarderLabel
}

func (h HandForwarder) dir() string { return filepath.Join(h.AgenthailState, "codex-ws") }

func (h HandForwarder) defaultPlist() string {
	return filepath.Join(h.UserHome, "Library", "LaunchAgents", handForwarderLabel+".plist")
}

// plists names the agent's plist where launchd loaded it from, and the
// standard LaunchAgents path.
func (h HandForwarder) plists(printed string) []string {
	paths := []string{h.defaultPlist()}
	scanner := bufio.NewScanner(strings.NewReader(printed))
	for scanner.Scan() {
		line := strings.TrimSpace(scanner.Text())
		if path, ok := strings.CutPrefix(line, "path = "); ok && strings.HasSuffix(path, ".plist") && path != paths[0] {
			paths = append(paths, path)
		}
	}
	return paths
}

// Present looks only under this home, so a daemon run with a scratch HOME
// never unloads the person's real agent.
func (h HandForwarder) Present() bool {
	for _, path := range []string{h.defaultPlist(), h.dir()} {
		if _, err := os.Lstat(path); err == nil {
			return true
		}
	}
	return false
}

// Remove unloads the agent and deletes its plist and its directory. The
// caller decides that no Codex Desktop depends on it.
func (h HandForwarder) Remove() error {
	if !h.Present() {
		return nil
	}
	printed, loadErr := h.launchctl("print", h.service())
	if loadErr == nil {
		if output, err := h.launchctl("bootout", h.service()); err != nil {
			return fmt.Errorf("launchctl bootout %s: %w (%s)", h.service(), err, strings.TrimSpace(output))
		}
	}
	var failures []error
	for _, path := range h.plists(printed) {
		if err := os.Remove(path); err != nil && !errors.Is(err, os.ErrNotExist) {
			failures = append(failures, err)
		}
	}
	if err := os.RemoveAll(h.dir()); err != nil {
		failures = append(failures, err)
	}
	return errors.Join(failures...)
}
