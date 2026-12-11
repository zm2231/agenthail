package daemon

import "github.com/zm2231/agenthail/internal/projectresolve"

func (d *Daemon) projectLedgerKeys() (*projectresolve.ProjectLedgerKeys, error) {
	return projectresolve.NewProjectLedgerKeys(d.Registry, d.hostIdentity().ID)
}
