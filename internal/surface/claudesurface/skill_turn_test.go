package claudesurface

import (
	"context"
	"errors"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/testkit"
)

// The records Claude Code writes when a turn launches a skill: the Skill call, its result, the skill's instructions as a
// meta user record naming the call, then the turn going on with them.
const skillLaunchRecords = `{"type":"assistant","uuid":"a1-skill","timestamp":"2026-11-30T08:06:13Z","message":{"id":"m1","stop_reason":"tool_use","content":[{"type":"text","text":"Running the review now."},{"type":"tool_use","id":"toolu_skill","name":"Skill","input":{"skill":"codex-review"}}]}}
{"type":"user","uuid":"u1-result","timestamp":"2026-11-30T08:06:14Z","promptId":"p1","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_skill","content":"Launching skill: codex-review"}]}}
{"type":"user","uuid":"u1-skill","timestamp":"2026-11-30T08:06:14.01Z","isMeta":true,"sourceToolUseID":"toolu_skill","promptId":"p1","message":{"role":"user","content":[{"type":"text","text":"Base directory for this skill: /skills/codex-review\n\n# codex-review\n\nRun the reviewer."}]}}
{"type":"assistant","uuid":"a2-bash","timestamp":"2026-11-30T08:06:19Z","message":{"id":"m2","stop_reason":"tool_use","content":[{"type":"tool_use","id":"toolu_bash","name":"Bash","input":{"command":"codex review"}}]}}
`

func TestASkillLaunchedMidTurnKeepsTheTurnRunning(t *testing.T) {
	path, session, cursor := baselineCompletions(t)
	testkit.AppendFile(t, path, `{"type":"user","uuid":"u1","timestamp":"2026-11-30T08:06:00Z","message":{"content":"review the branch"}}`+"\n", skillLaunchRecords)
	claude := NewClaude(nil, t.TempDir())
	session.Surface, session.Status = surface.KindClaude, surface.StatusBusy
	observation, _, err := claude.observe(context.Background(), session)
	if err != nil || observation.Status != surface.StatusBusy || observation.ActiveTurnID != "u1" || observation.CompletedTurnID != "m0" {
		t.Fatalf("skill launch observation=%+v err=%v", observation, err)
	}
	if batch, err := claude.ReadCompletions(context.Background(), session, cursor); err != nil || len(batch.Events) != 0 {
		t.Fatalf("skill launch completed a turn: %+v err=%v", batch.Events, err)
	}

	testkit.AppendFile(t, path,
		`{"type":"user","uuid":"u1-bash","timestamp":"2026-11-30T08:06:30Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_bash","content":"clean"}]}}`+"\n",
		`{"type":"assistant","uuid":"a3","timestamp":"2026-11-30T08:06:40Z","message":{"id":"m3","stop_reason":"end_turn","content":[{"type":"text","text":"Review is clean."}]}}`+"\n",
		`{"type":"system","subtype":"turn_duration","timestamp":"2026-11-30T08:06:41Z"}`+"\n")
	batch, err := claude.ReadCompletions(context.Background(), session, cursor)
	if err != nil || len(batch.Events) != 1 || batch.Events[0].ID != "m3" || batch.Events[0].InputID != "u1" || batch.Events[0].User != "review the branch" {
		t.Fatalf("turn completions=%+v err=%v", batch.Events, err)
	}
	session.Status = surface.StatusIdle
	if observation, _, err := claude.observe(context.Background(), session); err != nil || observation.Status != surface.StatusIdle || observation.CompletedTurnID != "m3" {
		t.Fatalf("finished turn observation=%+v err=%v", observation, err)
	}
}

func TestASkillLaunchedMidTurnStartsNoTurnInTheStream(t *testing.T) {
	path := writeTranscript(t, closedTurnRecords)
	session := seededClaudeStreamSession(t, path, "")
	testkit.AppendFile(t, path, `{"type":"user","uuid":"u1","timestamp":"2026-11-30T08:06:00Z","message":{"content":"review the branch"}}`+"\n", skillLaunchRecords)
	var starts []string
	done := 0
	err := NewClaude(nil, t.TempDir()).Stream(context.Background(), session, "", func(event surface.StreamEvent) {
		if event.TurnStart {
			starts = append(starts, event.TurnID)
		}
		if event.Kind == "done" {
			done++
		}
	}, 150*time.Millisecond)
	if !errors.Is(err, surface.ErrStreamWindow) || len(starts) != 1 || starts[0] != "u1" || done != 0 {
		t.Fatalf("turn starts=%v done=%d err=%v", starts, done, err)
	}
}
