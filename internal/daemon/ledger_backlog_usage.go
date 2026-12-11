package daemon

import (
	"context"
	"encoding/json"
	"slices"
	"sync"
	"time"

	"github.com/zm2231/agenthail/internal/claudepick"
	"github.com/zm2231/agenthail/internal/daemon/usage"
	"github.com/zm2231/agenthail/internal/ledger"
	"github.com/zm2231/agenthail/internal/registry"
)

func (d *Daemon) ledgerUsageReader(ctx context.Context, now time.Time) ledger.UsageReader {
	local := sync.OnceValue(func() []usage.Set { return d.localUsageSets(ctx, now) })
	remote := sync.OnceValue(func() []usage.Set { return d.remoteUsageSets(ctx) })
	return usageReaderOver(local, remote, d.localHost().ID, now)
}

func parkUsageSet(sets []usage.Set, target ledger.ParkUsageTarget) (usage.Set, bool) {
	for _, set := range sets {
		if set.Provider != target.Provider || set.Problem != "" || (target.HostID != "" && set.HostID != target.HostID) {
			continue
		}
		if target.Provider == "claude" && !(target.Root == "" && set.Primary || target.Root != "" && (set.Name == target.Root || set.Root == target.Root)) {
			continue
		}
		return set, true
	}
	return usage.Set{}, false
}

func parkHeadroom(sets []usage.Set, target ledger.ParkUsageTarget, now time.Time) ledger.Headroom {
	set, ok := parkUsageSet(sets, target)
	if !ok || slices.ContainsFunc(set.Meters, func(m usage.Meter) bool { return m.Aged }) {
		return ledger.Headroom{}
	}
	read, room, frees := claudepick.Headroom(claudeUsageCandidates([]usage.Set{set}, now)[0])
	return ledger.Headroom{Known: read, Room: room, Frees: frees}
}

func (d *Daemon) stampPark(ctx context.Context, path string, body []byte, now time.Time) []byte {
	if path != "/api/v1/ledger/work" {
		return body
	}
	body = stampPersonParkFrom(body, d.localHost().ID, func(id string) bool {
		_, found, err := d.Registry.Ask(id)
		return err == nil && found
	})
	limited := func(session string) (registry.LimitResume, bool) {
		stop, ok, err := d.Registry.LimitResumeFor(session)
		return stop, ok && err == nil
	}
	return stampUsageParkFrom(body, d.localHost().ID, func() []usage.Set { return d.localUsageSets(ctx, now) }, limited, now)
}

func stampUsageParkFrom(body []byte, here string, local func() []usage.Set, limited func(session string) (registry.LimitResume, bool), now time.Time) []byte {
	var req ledger.WorkRequest
	if json.Unmarshal(body, &req) != nil || req.Action != ledger.WorkPark || req.Park == nil || req.Park.Kind != ledger.ParkUsage || req.Park.Usage == nil {
		return body
	}
	target := *req.Park.Usage
	if target.HostID != "" && target.HostID != here {
		return body
	}
	target.HostID = here
	sets := local()
	if target.Provider == "claude" && target.Root == "" {
		for _, session := range []string{req.ForSession, req.SessionID} {
			if stop, found := limited(session); session != "" && found {
				if _, known := parkUsageSet(sets, ledger.ParkUsageTarget{Provider: "claude", HostID: here, Root: stop.AccountKey}); known {
					target.Root = stop.AccountKey
					if target.ResetsAt.IsZero() && stop.ResetsAt.After(now) {
						target.ResetsAt = stop.ResetsAt
					}
					break
				}
			}
		}
	}
	set, ok := parkUsageSet(sets, target)
	if ok && target.Provider == "claude" && target.Root == "" {
		target.Root = set.Name
	}
	if ok && target.ResetsAt.IsZero() {
		if room := parkHeadroom([]usage.Set{set}, target, now); room.Known && !room.Room {
			target.ResetsAt = room.Frees
		}
	}
	return patchPark(body, "usage", target)
}

func stampPersonParkFrom(body []byte, here string, held func(askID string) bool) []byte {
	var req ledger.WorkRequest
	if json.Unmarshal(body, &req) != nil || req.Action != ledger.WorkPark || req.Park == nil || req.Park.Kind != ledger.ParkPerson || req.Park.Person == nil {
		return body
	}
	question := *req.Park.Person
	if question.AskID == "" || question.HostID != "" || !held(question.AskID) {
		return body
	}
	question.HostID = here
	return patchPark(body, "person", question)
}

func patchPark(body []byte, field string, value any) []byte {
	var fields, park map[string]json.RawMessage
	if json.Unmarshal(body, &fields) != nil || json.Unmarshal(fields["park"], &park) != nil {
		return body
	}
	encoded, err := json.Marshal(value)
	if err != nil {
		return body
	}
	park[field] = encoded
	if fields["park"], err = json.Marshal(park); err != nil {
		return body
	}
	patched, err := json.Marshal(fields)
	if err != nil {
		return body
	}
	return patched
}
