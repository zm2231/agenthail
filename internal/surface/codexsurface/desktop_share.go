package codexsurface

import (
	"context"
	"errors"
	"fmt"
	"path/filepath"
	"time"

	"github.com/zm2231/agenthail/internal/codexforward"
)

// Codex Desktop's own minimum for an app-server daemon it will use.
var codexDesktopDaemonMinimum = [3]int{0, 141, 0}

func (h CodexHome) ControlSocket() string { return h.socketPath() }

func (h CodexHome) DesktopForwardState() string { return codexforward.StatePath(h.State) }

// ServesDesktopForward is whether this adapter drives a Codex Desktop on this
// machine alongside Codex's daemon, the only case where Desktop can share it.
// The forward sets the person's launchd environment, so only the account's
// own Agenthail state may serve it, never a daemon run under a scratch HOME.
func (c *Codex) ServesDesktopForward() bool {
	account := codexAccountHome()
	return c.managed && c.desktopURL != "" && codexDesktopRunsHere && account != "" && sameCodexPath(c.home.State, filepath.Join(account, ".agenthail"))
}

// DesktopCanShare starts Codex's daemon when it is stopped and reports
// whether Codex Desktop can run on it.
func (c *Codex) DesktopCanShare(ctx context.Context) error {
	if !c.ServesDesktopForward() {
		return errors.New("Agenthail does not drive Codex Desktop from this Codex home")
	}
	client, err := c.openManaged(ctx)
	if err != nil {
		return err
	}
	managed, _ := client.(*managedCodexClient)
	_ = client.Close()
	switch {
	case managed == nil || !managed.versionKnown:
		return errors.New("Codex's app-server daemon did not report its version")
	case versionBefore(managed.version, codexDesktopDaemonMinimum):
		v, least := managed.version, codexDesktopDaemonMinimum
		return fmt.Errorf("Codex's app-server daemon is %d.%d.%d, and Codex Desktop needs %d.%d.%d or later; update Codex", v[0], v[1], v[2], least[0], least[1], least[2])
	}
	return nil
}

// SharedDesktopURL is the URL that puts Codex Desktop on Codex's daemon, or
// why Desktop cannot share it.
func (c *Codex) SharedDesktopURL(ctx context.Context) (string, error) {
	if err := c.DesktopCanShare(ctx); err != nil {
		return "", err
	}
	state, err := codexforward.Load(c.home.DesktopForwardState())
	if err != nil {
		return "", err
	}
	if err := codexforward.Probe(ctx, state); err != nil {
		return "", err
	}
	return state.URL(), nil
}

// SetDesktopConnections names how many Codex Desktop connections run
// through Agenthail's forward. A Desktop with no debugging port can only be
// known to share the daemon this way.
func (c *Codex) SetDesktopConnections(count func() int) {
	c.sharedMu.Lock()
	c.desktopConnections = count
	c.sharedMu.Unlock()
}

// DesktopStranded is a running Codex Desktop that reaches no app-server:
// none of its own, and no connection through Agenthail's forward. Codex
// Desktop tries its shared address only at launch, so it stays this way.
// A Desktop younger than this may still be connecting or starting its own.
const desktopSettleTime = 30 * time.Second

func (c *Codex) DesktopStranded() bool {
	if connected, known := c.forwardVerdict(); !known || connected || !c.ServesDesktopForward() {
		return false
	}
	desktop, running := runningDesktop()
	return running && desktop.age >= desktopSettleTime && !desktopRunsAppServer(desktop.pid)
}

func (c *Codex) desktopConnected() bool {
	connected, _ := c.forwardVerdict()
	return connected
}

// forwardVerdict is whether Codex Desktop runs through Agenthail's forward,
// and whether this process can tell. Only Desktop is given the forward's
// URL, so a live connection proves it shared; none proves nothing, since
// Desktop may reach the daemon some other way.
func (c *Codex) forwardVerdict() (connected, known bool) {
	c.sharedMu.Lock()
	count := c.desktopConnections
	c.sharedMu.Unlock()
	if count == nil {
		return false, false
	}
	return count() > 0, true
}
