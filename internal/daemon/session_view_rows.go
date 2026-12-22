package daemon

import (
	"bytes"
	"encoding/json"
	"fmt"
	"sync"

	"github.com/zm2231/agenthail/internal/daemon/prwatch"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

type presentationFingerprint struct {
	epoch      string
	generation uint64
	row        dashboardSession
	raw        json.RawMessage
}

type presentationMergedFields struct {
	WaitingOn       json.RawMessage `json:"waitingOn"`
	BackgroundTasks json.RawMessage `json:"backgroundTasks"`
	UsageLimit      json.RawMessage `json:"usageLimit"`
	TurnStop        json.RawMessage `json:"turnStop"`
}

// Every projection write takes a new generation, so an unchanged generation means an unchanged projection.
type presentationFingerprints struct {
	mu   sync.Mutex
	rows map[string]presentationFingerprint
}

// presentationReader holds the projections one read matched, so what other reads do to the shared cache cannot reach it.
type presentationReader struct {
	cache       *presentationFingerprints
	projections map[string]presentationFingerprint
	behind      bool
}

func (c *presentationFingerprints) reader() presentationReader {
	return presentationReader{cache: c, projections: map[string]presentationFingerprint{}}
}

func (r *presentationReader) stale(id string, generation uint64) bool {
	r.cache.mu.Lock()
	cached, ok := r.cache.rows[id]
	r.cache.mu.Unlock()
	if !ok || cached.generation != generation {
		r.behind = r.behind || cached.generation > generation
		return true
	}
	r.projections[id] = cached
	return false
}

// A generation that went back may be reused for another projection, so nothing matched beside it can be trusted.
func (r *presentationReader) valid(epoch string) bool {
	if r.behind {
		return false
	}
	for _, matched := range r.projections {
		if matched.epoch != epoch {
			return false
		}
	}
	return true
}

func (r *presentationReader) decode(read registry.CatalogPresentation) error {
	for _, row := range read.Rows {
		raw, ok := read.Fingerprints[row.ID]
		if !ok {
			continue
		}
		decoded := presentationFingerprint{epoch: read.HostEpoch, generation: row.Freshness.Generation, raw: raw}
		if err := json.Unmarshal(raw, &decoded.row); err != nil {
			return fmt.Errorf("read presentation %s: %w", row.ID, err)
		}
		r.projections[row.ID] = decoded
	}
	return nil
}

func (c *presentationFingerprints) adopt(read registry.CatalogPresentation, projections map[string]presentationFingerprint, reset bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.rows == nil || reset {
		c.rows = make(map[string]presentationFingerprint, len(projections))
	}
	for id := range read.Fingerprints {
		c.rows[id] = projections[id]
	}
	if !read.History {
		return
	}
	for id := range c.rows {
		if _, live := projections[id]; !live {
			delete(c.rows, id)
		}
	}
}

func presentationRow(record registry.CatalogPresentationRow, source presentationFingerprint, prViews func([]registry.SessionPR) []prwatch.View) (dashboardSession, error) {
	row := source.row
	row.Holders, row.Plan, row.Runtime, row.ClaudeConfigRoot = nil, nil, nil, nil
	row.Name, row.Surface, row.Status, row.Ended, row.Cwd = record.Name, surface.SurfaceKind(record.Surface), surface.SessionStatus(record.Status), record.Ended, record.Cwd
	row.LastActive, row.RuntimeKind, row.Source, row.Transport = record.LastActive, surface.RuntimeKind(record.RuntimeKind), record.Source, record.Transport
	row.UnavailableReason, row.QueueCount, row.RegisteredAt = record.UnavailableReason, record.QueueCount, record.RegisteredAt
	if record.Subagent == nil {
		row.Subagent = nil
	} else {
		subagent := surface.Subagent{}
		if row.Subagent != nil {
			subagent = *row.Subagent
		}
		subagent.ParentID, subagent.RootID, subagent.Depth, subagent.Nickname, subagent.Role = record.Subagent.ParentID, record.Subagent.RootID, record.Subagent.Depth, record.Subagent.Nickname, record.Subagent.Role
		row.Subagent = &subagent
	}
	row.WaitingOn, row.BackgroundTasks, row.UsageLimit, row.TurnStop = nil, nil, nil, nil
	if len(record.WaitingOn)+len(record.BackgroundTasks)+len(record.UsageLimit)+len(record.TurnStop) > 0 {
		var projected presentationMergedFields
		if err := json.Unmarshal(source.raw, &projected); err != nil {
			return row, err
		}
		var err error
		if row.WaitingOn, err = mergedPresentationField[surface.Waiting](projected.WaitingOn, record.WaitingOn); err != nil {
			return row, err
		}
		if row.BackgroundTasks, err = mergedPresentationField[surface.BackgroundTasks](projected.BackgroundTasks, record.BackgroundTasks); err != nil {
			return row, err
		}
		if row.UsageLimit, err = mergedPresentationField[surface.UsageLimit](projected.UsageLimit, record.UsageLimit); err != nil {
			return row, err
		}
		if row.TurnStop, err = mergedPresentationField[surface.TurnStop](projected.TurnStop, record.TurnStop); err != nil {
			return row, err
		}
	}
	switch {
	case record.Alias.Valid:
		row.Alias = record.Alias.String
	case record.HostID == "":
		row.Alias = ""
	}
	if record.HostID == "" {
		row.Archived, row.StartedBy, row.Task = record.Archived, record.StartedBy, record.Task
		row.PinnedAt = record.PinnedAt
		row.ReadState = record.ReadState
		row.Snooze = snoozeRow(record.Snooze)
		row.EndTurn = endTurnRow(record.TurnEnd)
		row.Ask = askRow(record.Ask)
		row.Worktree = workRow(record.Work)
		row.Launches = newLaunchViews(record.Launches)
		row.Move = moveRow(record.Move)
		row.PRs = nil
		if len(record.PRs) > 0 {
			row.PRs = prViews(record.PRs)
		}
	}
	return row, nil
}

func mergedPresentationField[T any](projected, column json.RawMessage) (*T, error) {
	if len(column) == 0 {
		return nil, nil
	}
	merged, err := jsonMergePatch(projected, column)
	if err != nil || merged == nil {
		return nil, err
	}
	var value T
	if err := json.Unmarshal(merged, &value); err != nil {
		return nil, err
	}
	return &value, nil
}

func jsonMergePatch(target, patch json.RawMessage) (json.RawMessage, error) {
	var patchValue, targetValue any
	if err := decodeJSONNumber(patch, &patchValue); err != nil {
		return nil, err
	}
	if len(target) > 0 {
		if err := decodeJSONNumber(target, &targetValue); err != nil {
			return nil, err
		}
	}
	merged := mergePatchValue(targetValue, patchValue)
	if merged == nil {
		return nil, nil
	}
	return json.Marshal(merged)
}

func decodeJSONNumber(raw json.RawMessage, value *any) error {
	decoder := json.NewDecoder(bytes.NewReader(raw))
	decoder.UseNumber()
	return decoder.Decode(value)
}

func mergePatchValue(target, patch any) any {
	patchObject, ok := patch.(map[string]any)
	if !ok {
		return patch
	}
	targetObject, ok := target.(map[string]any)
	if !ok {
		targetObject = map[string]any{}
	}
	for key, value := range patchObject {
		if value == nil {
			delete(targetObject, key)
			continue
		}
		targetObject[key] = mergePatchValue(targetObject[key], value)
	}
	return targetObject
}
