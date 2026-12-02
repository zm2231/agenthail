package daemon

import (
	"context"
	"encoding/json"
	"time"

	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
)

type rowPresenter struct {
	now      time.Time
	leads    map[string]bool
	replaced map[string][]registry.CoordinatorTenure
	needs    *needSources
	others   map[string]dashboardSession
}

func (d *Daemon) rowPresenter(now time.Time) (rowPresenter, error) {
	leads, err := d.Registry.LocalLeadSessions()
	if err != nil {
		return rowPresenter{}, err
	}
	replaced, err := d.Registry.ReplacedLeadTenures()
	if err != nil {
		return rowPresenter{}, err
	}
	return rowPresenter{now: now, leads: leads, replaced: replaced}, nil
}

func (p rowPresenter) present(row *dashboardSession, localID string) {
	if localID != "" {
		row.ReplacedLead = nil
		if tenures, replaced := p.replaced[localID]; replaced && !p.leads[localID] {
			row.ReplacedLead = tenures
		}
	}
	display := sessionDisplay(*row, p.now)
	row.Display = &display
	if _, _, remote := hosts.Split(row.ID); !remote {
		row.Attention = rowAttention(*row)
	}
	if p.needs != nil {
		p.needs.settle(row, p.others)
	}
}

// settleNeed gives a row only the need this host settles for it now, for a paired host that presents the rest itself.
func (p rowPresenter) settleNeed(row *dashboardSession) {
	presented := *row
	p.present(&presented, localSessionID(presented.ID))
	row.Attention, row.HeldBy, row.HeldByName, row.SetAside = presented.Attention, presented.HeldBy, presented.HeldByName, presented.SetAside
}

// settledRowPresenter decides each row's need by the rule that builds Needs you, against the other rows of the current
// session view, so a row read on its own agrees with Needs you in whatever state it was read.
func (d *Daemon) settledRowPresenter(ctx context.Context, now time.Time) (rowPresenter, error) {
	presenter, err := d.rowPresenter(now)
	if err != nil {
		return rowPresenter{}, err
	}
	build, err := d.currentSessionView(ctx)
	if err != nil {
		return rowPresenter{}, err
	}
	sources := d.needSources()
	presenter.needs = &sources
	presenter.others = make(map[string]dashboardSession, len(build.rows))
	for id, row := range build.rows {
		presenter.others[id] = *row
	}
	return presenter, nil
}

func (d *Daemon) presentedRow(ctx context.Context, sessionID string, archived bool, now time.Time) (*dashboardSession, error) {
	stored, found, err := d.Registry.CatalogProjection(sessionID)
	if err != nil || !found {
		return nil, err
	}
	var row dashboardSession
	if err := json.Unmarshal([]byte(stored), &row); err != nil {
		return nil, err
	}
	presenter, err := d.settledRowPresenter(ctx, now)
	if err != nil {
		return nil, err
	}
	if viewed, ok := presenter.others[sessionID]; ok {
		row.TurnState = viewed.TurnState
	}
	row.Archived = archived
	presenter.present(&row, localSessionID(sessionID))
	return &row, nil
}

func localSessionID(id string) string {
	if _, _, remote := hosts.Split(id); remote {
		return ""
	}
	return id
}
