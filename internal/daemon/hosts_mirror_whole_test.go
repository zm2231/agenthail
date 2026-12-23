package daemon

import (
	"fmt"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/testkit"
)

func TestAPairedHostsSessionsAndLeadAppearAndLeaveTogether(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	ids := make([]string, 80)
	for i := range ids {
		ids[i] = fmt.Sprintf("remote-%02d", i)
	}
	remote := newFederationNode(t, ids...)
	repo := widgetRepo(t, "https://github.com/example/widget.git")
	for _, id := range ids {
		moveSession(t, remote, id, repo, time.Now())
	}
	setLead(t, remote, widgetProject, repo, "widget-lead", ids[len(ids)-1], registry.CoordinatorChange{})
	remote.daemon.discoverCatalog(t.Context())
	remote.serve(t, nil)
	local := newFederationNode(t, "local-a")
	local.daemon.federation.downGrace = 200 * time.Millisecond
	local.start(t, testRoots(remote.server))

	until := func(what string, sessions int, change func()) {
		t.Helper()
		reading, done, seen := make(chan struct{}), make(chan struct{}), make(chan error, 1)
		go func() {
			for first := true; ; first = false {
				rows, err := local.reg.LiveHostSessions()
				if err == nil && len(rows) != 0 && len(rows) != len(ids) {
					err = fmt.Errorf("%d of %d sessions were listed", len(rows), len(ids))
				}
				if err == nil && len(rows) != 0 {
					var leads []registry.CoordinatorSpec
					if leads, err = local.reg.ProjectCoordinators(widgetProject); err == nil && len(leads) != 1 {
						err = fmt.Errorf("the sessions were listed with leads %v", leads)
					}
				}
				if first {
					close(reading)
				}
				select {
				case <-done:
					seen <- err
					return
				default:
				}
				if err != nil {
					seen <- err
					return
				}
			}
		}()
		<-reading
		change()
		testkit.Eventually(t, what, 20*time.Second, func() bool {
			rows, err := local.reg.LiveHostSessions()
			return err == nil && len(rows) == sessions
		})
		close(done)
		if err := <-seen; err != nil {
			t.Fatalf("%s: %v", what, err)
		}
	}
	until("the paired host's sessions listed", len(ids), func() { local.pair(t, remote, "vps") })
	until("the sessions of a host that is down left out", 0, func() {
		remote.gate.proxyDown.Store(true)
		remote.server.CloseClientConnections()
	})
	until("the sessions listed again", len(ids), func() { remote.gate.proxyDown.Store(false) })
}
