package daemon

import (
	"time"

	"github.com/zm2231/agenthail/internal/registry"
)

// launchesShown bounds the launches a session row carries, newest kept.
const launchesShown = 20

type launchView struct {
	ID             string                `json:"id"`
	Name           string                `json:"name"`
	Kind           string                `json:"kind"`
	State          string                `json:"state"`
	Until          string                `json:"until"`
	Cwd            string                `json:"cwd"`
	PID            int                   `json:"pid,omitempty"`
	Ports          []registry.LaunchPort `json:"ports,omitempty"`
	Listening      []int                 `json:"listening,omitempty"`
	ComposeProject string                `json:"composeProject,omitempty"`
	Volumes        []string              `json:"volumes,omitempty"`
	OutputDirs     []string              `json:"outputDirs,omitempty"`
	ExitCode       *int                  `json:"exitCode,omitempty"`
	StopReason     string                `json:"stopReason,omitempty"`
	Detail         string                `json:"detail,omitempty"`
	Log            string                `json:"log"`
	StartedAt      time.Time             `json:"startedAt"`
	EndedAt        time.Time             `json:"endedAt,omitzero"`
}

func newLaunchView(record registry.Launch) launchView {
	return launchView{ID: record.ID, Name: record.Name, Kind: record.Kind, State: record.State, Until: record.Lifetime, Cwd: record.Cwd, PID: record.PID, Ports: record.Ports, Listening: record.Listening,
		ComposeProject: record.ComposeProject, Volumes: record.Volumes, OutputDirs: record.OutputDirs, ExitCode: record.ExitCode, StopReason: record.StopReason, Detail: record.StopDetail, Log: record.LogPath,
		StartedAt: record.StartedAt.UTC(), EndedAt: record.EndedAt.UTC()}
}

func newLaunchViews(records []registry.Launch) []launchView {
	if len(records) == 0 {
		return nil
	}
	if len(records) > launchesShown {
		records = records[len(records)-launchesShown:]
	}
	views := make([]launchView, len(records))
	for i, record := range records {
		views[i] = newLaunchView(record)
	}
	return views
}
