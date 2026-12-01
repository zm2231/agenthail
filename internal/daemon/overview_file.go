package daemon

import (
	"encoding/json"
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"time"

	"github.com/zm2231/agenthail/internal/atomicfile"
	"github.com/zm2231/agenthail/internal/buildinfo"
	"github.com/zm2231/agenthail/internal/daemonctl"
)

const overviewSaveEvery = time.Minute

type savedOverview struct {
	Build   buildinfo.Identity `json:"build"`
	HostID  string             `json:"hostId"`
	SavedAt time.Time          `json:"savedAt"`
	State   dashboardState     `json:"state"`
}

func overviewPath() string {
	return filepath.Join(filepath.Dir(daemonctl.PidFilePath()), "overview.json")
}

// restoreOverview takes the overview the daemon saved before it stopped as
// its last built state, so after a restart a request is answered from it,
// marked stale, until the first build lands. A file that does not read, or
// that another build, host or catalog wrote, is ignored.
func (d *Daemon) restoreOverview(dashboard *dashboardServer) {
	data, err := os.ReadFile(overviewPath())
	if errors.Is(err, fs.ErrNotExist) {
		return
	}
	var saved savedOverview
	if err == nil {
		err = json.Unmarshal(data, &saved)
	}
	if err != nil {
		d.log.Printf("saved overview: %s; the first overview waits for its build", err)
		return
	}
	epoch, _, err := d.Registry.CatalogState()
	if err != nil || saved.Build != d.build || saved.HostID != d.localHost().ID || saved.State.HostEpoch != epoch {
		d.log.Printf("saved overview: written by another build, host or catalog; the first overview waits for its build")
		return
	}
	saved.State.Daemon = cloneDashboardDaemon(saved.State.Daemon)
	saved.State.Daemon["pid"] = os.Getpid()
	dashboard.stateMu.Lock()
	defer dashboard.stateMu.Unlock()
	if dashboard.stateAt.IsZero() {
		dashboard.state, dashboard.stateAt, dashboard.restored = saved.State, time.Now(), true
	}
}

// saveOverview writes the last built overview for the next start to read.
func (d *Daemon) saveOverview(dashboard *dashboardServer) {
	dashboard.stateMu.Lock()
	state, built := dashboard.state, !dashboard.stateAt.IsZero() && !dashboard.restored
	dashboard.stateMu.Unlock()
	if !built {
		return
	}
	data, err := json.Marshal(savedOverview{Build: d.build, HostID: d.localHost().ID, SavedAt: time.Now().UTC(), State: state})
	if err == nil {
		err = atomicfile.Write(overviewPath(), data, 0o600)
	}
	if err != nil {
		d.log.Printf("save the overview: %s", err)
	}
}

// saveOverviewSoon saves a newly built overview at most once every
// overviewSaveEvery, off the request that built it.
func (d *Daemon) saveOverviewSoon(dashboard *dashboardServer) {
	dashboard.saveMu.Lock()
	if dashboard.saving || time.Since(dashboard.savedAt) < overviewSaveEvery {
		dashboard.saveMu.Unlock()
		return
	}
	dashboard.saving, dashboard.savedAt = true, time.Now()
	dashboard.saveMu.Unlock()
	go func() {
		d.saveOverview(dashboard)
		dashboard.saveMu.Lock()
		dashboard.saving = false
		dashboard.saveMu.Unlock()
	}()
}
