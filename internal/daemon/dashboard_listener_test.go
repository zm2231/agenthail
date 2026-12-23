package daemon

import (
	"errors"
	"net"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/dashconfig"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/registry/registrytest"
)

func dashboardDaemon(t *testing.T, config dashconfig.Config) *Daemon {
	t.Helper()
	t.Setenv("HOME", t.TempDir())
	r, err := registry.Open(registrytest.Path(t))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { r.Close() })
	if err := dashconfig.Save(config); err != nil {
		t.Fatal(err)
	}
	return newTestDaemon(t, r, nil)
}

func loopbackListener(t *testing.T) net.Listener {
	t.Helper()
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { listener.Close() })
	return listener
}

func assertClosed(t *testing.T, listener net.Listener) {
	t.Helper()
	if err := listener.(*net.TCPListener).SetDeadline(time.Now()); !errors.Is(err, net.ErrClosed) {
		t.Fatalf("the refused listener on %s was left open: %v", listener.Addr(), err)
	}
}

func TestWithNoListenerHandedInTheDashboardBindsItsConfiguredAddressItself(t *testing.T) {
	holder := loopbackListener(t)
	d := dashboardDaemon(t, dashconfig.Config{Enabled: true, Listen: holder.Addr().String()})
	dashboard, err := d.startDashboard()
	if err == nil {
		dashboard.shutdown(testStopGrace)
		t.Fatalf("the dashboard started on %s while another listener held it", holder.Addr())
	}
	if !strings.Contains(err.Error(), "listen dashboard on "+holder.Addr().String()) {
		t.Fatalf("err=%v, want the dashboard's own bind of its configured address to fail", err)
	}
}

func TestADashboardListenerBoundToAnotherAddressIsRefusedAndClosed(t *testing.T) {
	configured := loopbackListener(t)
	d := dashboardDaemon(t, dashconfig.Config{Enabled: true, Listen: configured.Addr().String()})
	other := loopbackListener(t)
	d.SetDashboardListener(other)
	if dashboard, err := d.startDashboard(); err == nil || !strings.Contains(err.Error(), "not the configured "+configured.Addr().String()) {
		if dashboard != nil {
			dashboard.shutdown(testStopGrace)
		}
		t.Fatalf("err=%v, want the listener on another address refused", err)
	}
	assertClosed(t, other)
}

func TestADashboardListenerHandedToADisabledDashboardIsRefusedAndClosed(t *testing.T) {
	handed := loopbackListener(t)
	d := dashboardDaemon(t, dashconfig.Config{Enabled: false, Listen: handed.Addr().String()})
	d.SetDashboardListener(handed)
	if _, err := d.startDashboard(); err == nil || !strings.Contains(err.Error(), "disabled") {
		t.Fatalf("err=%v, want a handed listener refused while the dashboard is disabled", err)
	}
	assertClosed(t, handed)
}
