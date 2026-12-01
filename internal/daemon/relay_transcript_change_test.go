package daemon

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/claudesurface"
	"github.com/zm2231/agenthail/internal/surface/surfacetest"
)

func claudeTurnRecords(id string, at time.Time) []string {
	stamp := at.UTC().Format(time.RFC3339Nano)
	return []string{
		fmt.Sprintf(`{"type":"user","uuid":"input-%s","timestamp":%q,"message":{"content":"request %s"}}`, id, stamp, id),
		fmt.Sprintf(`{"type":"assistant","timestamp":%q,"message":{"id":"%s","stop_reason":"end_turn","content":[{"type":"text","text":"answer %s"}]}}`, stamp, id, id),
		fmt.Sprintf(`{"type":"system","subtype":"turn_duration","timestamp":%q}`, stamp),
	}
}

func TestARelayKeepsForwardingAfterItsTranscriptIsRenumberedOrReplaced(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	path := filepath.Join(t.TempDir(), "transcript.jsonl")
	start := time.Date(2026, 11, 3, 10, 0, 0, 0, time.UTC)
	turn := func(id string, minute int) {
		for _, record := range claudeTurnRecords(id, start.Add(time.Duration(minute)*time.Minute)) {
			surfacetest.AppendLine(t, path, record)
		}
	}
	turn("baseline", 0)
	d, r, target, source, to := daemonFixture(t)
	source.Surface = surface.KindClaude
	source.RuntimeKind = surface.RuntimeClaudeCLI
	source.Transcript = path
	if err := r.RecordObservedSession(source); err != nil {
		t.Fatal(err)
	}
	other := to
	other.ID = "other"
	target.sessions[other.ID] = other
	if err := r.RecordObservedSession(other); err != nil {
		t.Fatal(err)
	}
	reader := func() *claudesurface.Claude { return claudesurface.NewClaude(nil, t.TempDir()) }
	if err := r.PrepareRelaySource(context.Background(), reader(), &source, registry.HandoffTurnFinished); err != nil {
		t.Fatal(err)
	}
	relay, err := r.AddRoute(source.ID, to.ID, ".*")
	if err != nil {
		t.Fatal(err)
	}
	route := func() registry.RouteRow {
		t.Helper()
		routes, err := r.ListRoutes()
		if err != nil {
			t.Fatal(err)
		}
		for _, route := range routes {
			if route.ID == relay {
				return route
			}
		}
		t.Fatalf("relay %d is gone: %+v", relay, routes)
		return registry.RouteRow{}
	}
	forwarded := func() []string {
		t.Helper()
		items, err := r.ListQueue(false, nil)
		if err != nil {
			t.Fatal(err)
		}
		var answers []string
		for _, item := range items {
			if item.SessionID == to.ID {
				answers = append(answers, item.Message[strings.LastIndex(item.Message, "] ")+2:])
			}
		}
		return answers
	}
	expect := func(step string, answers ...string) {
		t.Helper()
		d.syncRelays(context.Background(), reader(), &source)
		got := route()
		if got.LastError != "" || got.State != registry.RelayActive {
			t.Fatalf("%s: relay is %s: %q", step, got.State, got.LastError)
		}
		if have := forwarded(); strings.Join(have, ",") != strings.Join(answers, ",") {
			t.Fatalf("%s: forwarded %q, want %q", step, have, answers)
		}
	}

	turn("one", 1)
	expect("before any change", "answer one")

	cursor, err := r.RelaySourceCursor(source.ID)
	if err != nil {
		t.Fatal(err)
	}
	var saved map[string]any
	if err := json.Unmarshal([]byte(cursor), &saved); err != nil {
		t.Fatal(err)
	}
	saved["Identity"] = fmt.Sprintf("renumbered-device:%v", saved["Identity"])
	renumbered, err := json.Marshal(saved)
	if err != nil {
		t.Fatal(err)
	}
	if err := r.CaptureRelayCompletions(source.ID, cursor, surface.CompletionBatch{Cursor: string(renumbered)}); err != nil {
		t.Fatal(err)
	}
	turn("two", 2)
	expect("after the volume was renumbered", "answer one", "answer two")

	var rewritten []string
	for _, id := range []string{"baseline", "one", "two"} {
		minute := map[string]int{"baseline": 0, "one": 1, "two": 2}[id]
		rewritten = append(rewritten, claudeTurnRecords(id, start.Add(time.Duration(minute)*time.Minute))...)
	}
	rewritten = append([]string{`{"type":"summary","summary":"rewritten"}`}, append(rewritten, claudeTurnRecords("three", start.Add(3*time.Minute))...)...)
	surfacetest.ReplaceTranscript(t, path, rewritten...)
	expect("after the transcript was replaced", "answer one", "answer two", "answer three")

	if err := r.PrepareRelaySource(context.Background(), reader(), &source, registry.HandoffTurnFinished); err != nil {
		t.Fatalf("adding the same relay again: %v", err)
	}
	if _, err := r.AddRoute(source.ID, other.ID, ".*"); err != nil {
		t.Fatal(err)
	}

	if err := os.Rename(path, path+".gone"); err != nil {
		t.Fatal(err)
	}
	d.syncRelays(context.Background(), reader(), &source)
	if got := route(); got.State != registry.RelayFailed || got.LastError == "" {
		t.Fatalf("an unreadable source left the relay %s: %q", got.State, got.LastError)
	}
	if err := os.Rename(path+".gone", path); err != nil {
		t.Fatal(err)
	}
	turn("four", 4)
	expect("after the transcript came back", "answer one", "answer two", "answer three", "answer four")
}
