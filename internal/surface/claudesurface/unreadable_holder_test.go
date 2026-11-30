package claudesurface

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/claudesurface/claudetest"
	"github.com/zm2231/agenthail/internal/testkit"
)

// sharedWithAnUnreadableHolder returns two live holders whose later record is half written, and that record as it read.
func sharedWithAnUnreadableHolder(t *testing.T) (sharedConversationFixture, []byte) {
	t.Helper()
	shared := newSharedConversation(t)
	path := holderRecordPath(shared.fixture, shared.later)
	record, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(`{"pid":`), 0o600); err != nil {
		t.Fatal(err)
	}
	return shared, record
}

func assertBusyNamingTheUnreadableHolder(t *testing.T, err error, shared sharedConversationFixture) {
	t.Helper()
	var busy *surface.AdoptBusyError
	if !errors.As(err, &busy) || !strings.Contains(busy.Reason, fmt.Sprintf("Claude process %d", shared.later.PID)) {
		t.Fatalf("err=%v, want it busy naming process %d", err, shared.later.PID)
	}
}

func assertBothHoldersRun(t *testing.T, shared sharedConversationFixture, action string) {
	t.Helper()
	for _, holder := range []*claudetest.Holder{shared.first, shared.later} {
		if err := syscall.Kill(holder.PID, 0); err != nil {
			t.Fatalf("a refused %s stopped process %d: %v", action, holder.PID, err)
		}
	}
}

func TestAMoveIsBusyWhileAnotherLiveProcessRecordIsUnreadable(t *testing.T) {
	shared, _ := sharedWithAnUnreadableHolder(t)
	session := &surface.Session{ID: sharedConversation, Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI}
	out, err := shared.adapter.PrepareMove(context.Background(), session, surface.AdoptRequest{StopTerminal: true})
	if err == nil {
		out.Release()
		t.Fatal("prepared a move while a live process that may hold the conversation could not be read")
	}
	assertBusyNamingTheUnreadableHolder(t, err, shared)
	assertBothHoldersRun(t, shared, "move")
}

func TestAnAdoptionIsBusyWhileAnotherLiveProcessRecordIsUnreadable(t *testing.T) {
	shared, _ := sharedWithAnUnreadableHolder(t)
	_, err := shared.adapter.AdoptSession(context.Background(), &surface.Session{ID: sharedConversation}, surface.AdoptRequest{StopTerminal: true})
	assertBusyNamingTheUnreadableHolder(t, err, shared)
	assertBothHoldersRun(t, shared, "adoption")
}

func TestAMoveThatWaitsCountsTheHolderWhoseRecordReadsAgain(t *testing.T) {
	shared, record := sharedWithAnUnreadableHolder(t)
	go func() {
		time.Sleep(300 * time.Millisecond)
		_ = os.WriteFile(holderRecordPath(shared.fixture, shared.later), record, 0o600)
	}()
	session := &surface.Session{ID: sharedConversation, Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI}
	out, err := shared.adapter.PrepareMove(context.Background(), session, surface.AdoptRequest{StopTerminal: true, Wait: 10 * time.Second})
	if err == nil {
		out.Release()
		t.Fatal("prepared a move of a conversation two processes hold")
	}
	if !surface.IsDeliveryRefused(err) || !strings.Contains(err.Error(), "close the others first") {
		t.Fatalf("err=%v, want the move refused for its two holders", err)
	}
	assertBothHoldersRun(t, shared, "move")
}

func TestAdoptingAHostedConversationIsUnchangedWhileAnotherProcessRecordIsUnreadable(t *testing.T) {
	fixture, host, c := hostResume(t)
	fixture.Transcript(fixtureConversation, fixture.Home)
	fixture.Record(fixtureConversation, fixture.Home, "")
	if _, err := c.AdoptSession(context.Background(), &surface.Session{ID: fixtureConversation}, surface.AdoptRequest{StopTerminal: true}); err != nil {
		t.Fatal(err)
	}
	other := fixture.Holder("conversation-other", fixture.Home)
	if err := os.WriteFile(holderRecordPath(fixture, other), []byte(`{"pid":`), 0o600); err != nil {
		t.Fatal(err)
	}
	again, err := c.AdoptSession(context.Background(), &surface.Session{ID: fixtureConversation}, surface.AdoptRequest{})
	if err != nil || !again.Unchanged {
		t.Fatalf("adopting a hosted conversation again: result=%+v err=%v", again, err)
	}
	if spawns := host.Spawns(t, fixtureConversation); len(spawns) != 1 {
		t.Fatalf("adopting a hosted conversation resumed it again: %+v", spawns)
	}
	if err := syscall.Kill(other.PID, 0); err != nil {
		t.Fatalf("the other process was stopped: %v", err)
	}
}

// A write that finds one readable holder is held while another live process's
// record cannot be read, since that process may hold the conversation too.
func TestAWriteIsHeldWhileAnotherHolderRecordIsUnreadable(t *testing.T) {
	shared, _ := sharedWithAnUnreadableHolder(t)
	session := surface.Session{ID: sharedConversation, Surface: surface.KindClaude, PID: shared.first.PID}
	err := shared.adapter.EnsureWritable(shared.ctx, &session)
	if !surface.IsDeliveryHeld(err) || !strings.Contains(err.Error(), fmt.Sprintf("Claude process %d", shared.later.PID)) {
		t.Fatalf("err=%v, want it held naming process %d", err, shared.later.PID)
	}
}

// A terminal process asked to stop that keeps running while its record
// cannot be read may still hold the conversation: the adoption gives up
// without resuming a second copy.
func TestAnAdoptionGivesUpWhenAStoppedTerminalKeepsRunningWithAnUnreadableRecord(t *testing.T) {
	fixture, host, c := hostResume(t)
	fixture.Transcript(fixtureConversation, fixture.Home)
	previous := claudeAdoptStopTimeout
	claudeAdoptStopTimeout = time.Second
	t.Cleanup(func() { claudeAdoptStopTimeout = previous })
	sessions := filepath.Join(fixture.Root, "sessions")
	if err := os.MkdirAll(sessions, 0o700); err != nil {
		t.Fatal(err)
	}
	ready := filepath.Join(t.TempDir(), "ready")
	terminal := exec.Command("sh", "-c", `trap ': > "$SESSIONS/$$.json"' TERM; : > "$READY"; while :; do sleep 0.05; done`)
	terminal.Env = append(os.Environ(), "SESSIONS="+sessions, "READY="+ready)
	if err := terminal.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		_ = terminal.Process.Kill()
		_ = terminal.Wait()
	})
	testkit.Eventually(t, "the terminal's stop trap", 10*time.Second, func() bool { _, err := os.Stat(ready); return err == nil })
	record, _ := json.Marshal(map[string]any{"pid": terminal.Process.Pid, "sessionId": fixtureConversation, "cwd": fixture.Home, "status": "idle", "kind": "interactive", "entrypoint": "cli", "startedAt": time.Now().UnixMilli()})
	if err := os.WriteFile(filepath.Join(sessions, strconv.Itoa(terminal.Process.Pid)+".json"), record, 0o600); err != nil {
		t.Fatal(err)
	}

	_, err := c.AdoptSession(context.Background(), &surface.Session{ID: fixtureConversation}, surface.AdoptRequest{StopTerminal: true})
	if !surface.IsDeliveryOutcomeUnknown(err) || !strings.Contains(err.Error(), "may still hold it") {
		t.Fatalf("err=%v, want an unknown outcome while the stopped terminal's record cannot be read", err)
	}
	if !claudeProcessAlive(terminal.Process.Pid) {
		t.Fatal("the terminal process exited, so the test did not hold its record unreadable")
	}
	if spawns := host.Spawns(t, fixtureConversation); len(spawns) != 0 {
		t.Fatalf("resumed while the terminal process may still hold it: %+v", spawns)
	}
}
