package daemon

import (
	"runtime"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/deliverypolicy"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/registry/registrytest"
)

func TestRestartOnTheSameRegistryWaitsForTheStoppedDaemonsDashboardBuild(t *testing.T) {
	store, err := registry.Open(registrytest.Path(t))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { store.Close() })
	building, release := make(chan struct{}), make(chan struct{})
	var once sync.Once
	holdTheBuild := func() deliverypolicy.Mode {
		stack := make([]byte, 64<<10)
		if strings.Contains(string(stack[:runtime.Stack(stack, false)]), ".rebuildDashboardState(") {
			once.Do(func() { close(building) })
			select {
			case <-release:
			case <-time.After(5 * time.Second):
			}
		}
		return deliverypolicy.Queue
	}
	_, stop := runDaemonWith(t, store, func(*Daemon) { store.SetBusyPolicy(holdTheBuild) })
	select {
	case <-building:
	case <-time.After(5 * time.Second):
		t.Fatal("the first dashboard build never read the registry")
	}
	stopped := make(chan struct{})
	go func() {
		defer close(stopped)
		stop()
	}()
	select {
	case <-stopped:
		close(release)
		t.Fatal("stop returned while the stopped daemon's dashboard build was still reading the registry")
	case <-time.After(time.Second):
	}
	close(release)
	<-stopped
	runDaemon(t, store)
}
