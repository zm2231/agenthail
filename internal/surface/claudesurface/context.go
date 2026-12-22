package claudesurface

import (
	"context"
	"encoding/json"
	"os"
	"strconv"
	"strings"
	"time"

	"github.com/zm2231/agenthail/internal/claudehost"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/transcript"
)

type claudeContextState struct {
	cursor              transcript.Cursor
	usage               surface.ContextUsage
	latestCommandAt     time.Time
	latestCommandDoneAt time.Time
	seenBoundaries      map[string]bool
	// oneMRequests records, per model base, whether the newest API request
	// Claude logged for that model carried the 1M context beta.
	oneMRequests map[string]bool
	model        string
}

type claudeContextRecord struct {
	UUID           string `json:"uuid"`
	Type           string `json:"type"`
	Subtype        string `json:"subtype"`
	IsSidechain    bool   `json:"isSidechain"`
	Timestamp      string `json:"timestamp"`
	RequestedModel string `json:"requestedModel"`
	Params         struct {
		Model string   `json:"model"`
		Betas []string `json:"betas"`
	} `json:"params"`
	CompactMetadata struct {
		PreTokens  int64 `json:"preTokens"`
		PostTokens int64 `json:"postTokens"`
	} `json:"compactMetadata"`
	Message struct {
		Model   string `json:"model"`
		Content any    `json:"content"`
		Usage   struct {
			InputTokens         int64 `json:"input_tokens"`
			CacheCreationTokens int64 `json:"cache_creation_input_tokens"`
			CacheReadTokens     int64 `json:"cache_read_input_tokens"`
			OutputTokens        int64 `json:"output_tokens"`
		} `json:"usage"`
	} `json:"message"`
}

func (c *Claude) ContextUsage(ctx context.Context, sess *surface.Session) (*surface.ContextUsage, error) {
	usage, model, err := c.transcriptContextUsage(ctx, sess)
	if err != nil {
		return nil, err
	}
	if listed, ok := c.hostedContext(ctx, sess, model); ok {
		if listed.ContextWindow > 0 {
			usage.ContextWindow, usage.ContextWindowSource, usage.WindowEstimated = listed.ContextWindow, ClaudeContextWindowSourceProvider, false
		}
		if reported := listed.AutoCompact; reported != nil {
			usage.AutoCompact = &surface.AutoCompact{Enabled: reported.Enabled, Window: reported.Window, Threshold: reported.Threshold, DecidedBy: reported.DecidedBy, Source: surface.AutoCompactSourceRuntime}
		}
	}
	if usage.UsedTokens == 0 && usage.ContextWindow == 0 && usage.CompactionCount == 0 {
		return nil, nil
	}
	return &usage, nil
}

// transcriptContextUsage is what the transcript records about the session's
// context, and the model of its latest reply.
func (c *Claude) transcriptContextUsage(ctx context.Context, sess *surface.Session) (surface.ContextUsage, string, error) {
	path, err := c.sessionTranscript(sess)
	if err != nil || path == "" {
		return surface.ContextUsage{}, "", err
	}
	info, err := os.Stat(path)
	if err != nil {
		if os.IsNotExist(err) {
			return surface.ContextUsage{}, "", nil
		}
		return surface.ContextUsage{}, "", err
	}
	c.contextMu.Lock()
	defer c.contextMu.Unlock()
	if c.contextState == nil {
		c.contextState = map[string]*claudeContextState{}
	}
	state := c.contextState[path]
	if state == nil || state.cursor.Reset(info) {
		state = &claudeContextState{seenBoundaries: map[string]bool{}}
		state.cursor.Reset(info)
		c.contextState[path] = state
	}
	if state.seenBoundaries == nil {
		state.seenBoundaries = map[string]bool{}
	}
	if state.oneMRequests == nil {
		state.oneMRequests = map[string]bool{}
	}
	visit := func(line []byte) error {
		var record claudeContextRecord
		if json.Unmarshal(line, &record) != nil || record.IsSidechain {
			return nil
		}
		at, _ := time.Parse(time.RFC3339Nano, record.Timestamp)
		switch {
		case record.Type == "api-request":
			oneM := false
			for _, beta := range record.Params.Betas {
				oneM = oneM || strings.HasPrefix(beta, "context-1m-")
			}
			if base := claudeModelBase(record.Params.Model); base != "" {
				state.oneMRequests[base] = oneM
			}
		case record.Type == "assistant":
			if record.Message.Model != claudeSyntheticModel {
				state.model = record.Message.Model
			}
			used := record.Message.Usage.InputTokens + record.Message.Usage.CacheCreationTokens + record.Message.Usage.CacheReadTokens
			if used > 0 && contextEventIsCurrent(at, state.usage.UpdatedAt) {
				state.usage.UsedTokens = used
				state.usage.InputTokens = record.Message.Usage.InputTokens
				state.usage.CachedInputTokens = record.Message.Usage.CacheCreationTokens + record.Message.Usage.CacheReadTokens
				state.usage.OutputTokens = record.Message.Usage.OutputTokens
				window := observeClaudeCurrentContextWindow(sess.ConfiguredModel, state.oneMRequests, record.RequestedModel, record.Message.Model)
				state.usage.ContextWindow = window.Window
				state.usage.ContextWindowSource = window.Source
				state.usage.WindowEstimated = false
				state.usage.UpdatedAt = at
			}
		case record.Type == "user":
			content := strings.TrimSpace(transcriptText(record.Message.Content))
			switch {
			case content == "/compact" && compactCommandIsNewer(at, state.usage.LastCompactedAt):
				state.rememberCommandTime(at)
			case strings.Contains(content, "<command-name>/compact</command-name>") && compactCommandIsNewer(at, state.usage.LastCompactedAt):
				state.rememberCommandTime(at)
			case strings.HasPrefix(content, "<local-command-stdout>"):
				state.rememberCommandCompletion(at)
			}
		case record.Type == "system" && record.Subtype == "compact_boundary":
			key := compactBoundaryKey(record)
			if state.seenBoundaries[key] {
				return nil
			}
			state.seenBoundaries[key] = true
			state.usage.CompactionCount++
			if contextEventIsCurrent(at, state.usage.LastCompactedAt) {
				state.usage.PreCompactTokens = record.CompactMetadata.PreTokens
				state.usage.PostCompactTokens = record.CompactMetadata.PostTokens
				state.usage.ReclaimedTokens = 0
				if record.CompactMetadata.PreTokens > record.CompactMetadata.PostTokens {
					state.usage.ReclaimedTokens = record.CompactMetadata.PreTokens - record.CompactMetadata.PostTokens
				}
				state.usage.LastCompactedAt = at
				if contextEventIsCurrent(at, state.usage.UpdatedAt) {
					state.usage.UsedTokens = record.CompactMetadata.PostTokens
					state.usage.InputTokens = 0
					state.usage.CachedInputTokens = 0
					state.usage.OutputTokens = 0
					state.usage.UpdatedAt = at
				}
			}
		case record.Type == "system" && record.Subtype == "local_command":
			state.rememberCommandCompletion(at)
		}
		return nil
	}
	if state.cursor.Offset == 0 {
		lines, offset, readErr := transcript.ReadRecentJSONLLines(ctx, path, 0, initialClaudeObservationBytes, maxClaudeTranscriptRecordBytes)
		if readErr != nil {
			return surface.ContextUsage{}, "", readErr
		}
		for _, line := range lines {
			if err := visit(line); err != nil {
				return surface.ContextUsage{}, "", err
			}
		}
		state.cursor.Offset = offset
	} else {
		offset, scanErr := transcript.ScanAppendedJSONL(ctx, path, state.cursor.Offset, maxClaudeTranscriptRecordBytes, visit)
		state.cursor.Offset = offset
		if scanErr != nil {
			return surface.ContextUsage{}, "", scanErr
		}
	}
	completedAt := state.usage.LastCompactedAt
	if state.latestCommandDoneAt.After(completedAt) {
		completedAt = state.latestCommandDoneAt
	}
	state.usage.Compacting = !state.latestCommandAt.IsZero() && state.latestCommandAt.After(completedAt)
	return state.usage, state.model, nil
}

// hostedContext is what Claude reported about the context of the session's
// main model, which only the host that runs the session hears. It holds
// while that model is the one the transcript last replied with.
func (c *Claude) hostedContext(ctx context.Context, sess *surface.Session, observedModel string) (claudehost.Session, bool) {
	observed := claudeModelBase(observedModel)
	if !claudeHosted(sess) || observed == "" {
		return claudehost.Session{}, false
	}
	listed, ok := c.host.session(ctx, sess.ID, sess.PID)
	if !ok || observed != claudeModelBase(listed.ContextModel) {
		return claudehost.Session{}, false
	}
	return listed, true
}

// observeClaudeCurrentContextWindow reports a 1M window on positive evidence
// for the replying model: its newest API request carried the 1M beta, the
// record's requestedModel is a [1m] model, or, for a record without
// requestedModel, the launch model was. Neither record carries a window size,
// and Claude runs some models at 1M without the beta or the tag, so a request
// or model without them leaves the window unknown rather than smaller.
func observeClaudeCurrentContextWindow(configuredModel string, oneMRequests map[string]bool, requestedModel, observedModel string) ClaudeContextWindowObservation {
	observedBase := claudeModelBase(observedModel)
	if observedBase != "" && oneMRequests[observedBase] {
		return ClaudeContextWindowObservation{Window: 1_000_000, Source: ClaudeContextWindowSourceRequest, Model: observedModel, Reliable: true}
	}
	if strings.TrimSpace(requestedModel) != "" {
		window := ObserveClaudeConfiguredContextWindow(requestedModel)
		if window.Window == 0 || observedBase == "" || claudeModelBase(requestedModel) != observedBase {
			return ClaudeContextWindowObservation{Source: ClaudeContextWindowSourceUnknown, Model: requestedModel}
		}
		window.Source = ClaudeContextWindowSourceTranscript
		return window
	}
	window := ObserveClaudeConfiguredContextWindow(configuredModel)
	configuredBase := claudeModelBase(configuredModel)
	if window.Window > 0 && configuredBase != "" && observedBase != "" && configuredBase != observedBase {
		return ClaudeContextWindowObservation{Source: ClaudeContextWindowSourceUnknown, Model: observedModel}
	}
	return window
}

func claudeModelBase(model string) string {
	model = strings.TrimSpace(model)
	if index := strings.IndexByte(model, '['); index >= 0 {
		model = model[:index]
	}
	return strings.TrimSpace(model)
}

func compactBoundaryKey(record claudeContextRecord) string {
	if record.UUID != "" {
		return record.UUID
	}
	return record.Timestamp + ":" + strconv.FormatInt(record.CompactMetadata.PreTokens, 10) + ":" + strconv.FormatInt(record.CompactMetadata.PostTokens, 10)
}

func contextEventIsCurrent(candidate, current time.Time) bool {
	return current.IsZero() || (!candidate.IsZero() && !candidate.Before(current))
}

func (s *claudeContextState) rememberCommandTime(at time.Time) {
	if contextEventIsCurrent(at, s.latestCommandAt) {
		s.latestCommandAt = at
	}
}

func (s *claudeContextState) rememberCommandCompletion(at time.Time) {
	if contextEventIsCurrent(at, s.latestCommandDoneAt) {
		s.latestCommandDoneAt = at
	}
}

func compactCommandIsNewer(commandAt, boundaryAt time.Time) bool {
	return boundaryAt.IsZero() || (!commandAt.IsZero() && commandAt.After(boundaryAt))
}
