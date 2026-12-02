package cli

import (
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/claudesurface/claudetest"
)

func TestSendToABusyClaudeSessionRidesItsPeerSocketWithTheSender(t *testing.T) {
	home := t.TempDir()
	t.Setenv("HOME", home)
	if err := os.MkdirAll(filepath.Join(home, ".agenthail"), 0700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(home, ".agenthail", "dashboard.json"), []byte(`{"busyDelivery":"steer"}`), 0600); err != nil {
		t.Fatal(err)
	}
	app, r, fixture, posts := liveClaudeApp(t)
	fixture.Listen()
	fixture.Transcript(originalConversation, fixture.Home)
	fixture.RecordStatus(originalConversation, fixture.Home, liveBridge, "busy", "", time.Now())
	peers := claudetest.ListenPeerManager(t, fixture.Home)
	sender := surface.Session{ID: "sender", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusIdle, Source: "vscode", Transport: "desktop"}
	if err := r.RecordObservedSession(sender); err != nil {
		t.Fatal(err)
	}
	t.Setenv("AGENTHAIL_SESSION_ID", sender.ID)

	output, err := captureStdout(t, func() error {
		return app.Run([]string{"send", "--json", "claude:" + originalConversation, "handoff"})
	})
	var receipt struct {
		Evidence string `json:"evidence"`
	}
	if err != nil || json.Unmarshal([]byte(output), &receipt) != nil || receipt.Evidence != string(surface.EvidenceTransportAccepted) {
		t.Fatalf("output=%q err=%v", output, err)
	}
	sends := peers.Sends()
	if len(sends) != 1 || sends[0].Source != sender.ID || sends[0].Message != "handoff" || sends[0].Target == "" {
		t.Fatalf("peer sends=%+v, want one framed from the sender", sends)
	}
	if posts.count("handoff") != 0 || r.QueueCount(originalConversation) != 0 {
		t.Fatalf("steered=%d queued=%d, want neither", posts.count("handoff"), r.QueueCount(originalConversation))
	}
	history, err := r.ListHistory(10, originalConversation)
	if err != nil || len(history) == 0 || history[0].Kind != "transport-accepted" || history[0].Message != "handoff" || history[0].SourceSessionID != sender.ID {
		t.Fatalf("history=%+v err=%v, want the message recorded from the sender", history, err)
	}
}

func TestAnAgentsNoQueueSendToABusyClaudeSessionGoesOverItsSocket(t *testing.T) {
	home := t.TempDir()
	t.Setenv("HOME", home)
	if err := os.MkdirAll(filepath.Join(home, ".agenthail"), 0700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(home, ".agenthail", "dashboard.json"), []byte(`{"busyDelivery":"steer"}`), 0600); err != nil {
		t.Fatal(err)
	}
	app, r, fixture, posts := liveClaudeApp(t)
	fixture.Listen()
	fixture.Transcript(originalConversation, fixture.Home)
	fixture.RecordStatus(originalConversation, fixture.Home, liveBridge, "busy", "", time.Now())
	peers := claudetest.ListenPeerManager(t, fixture.Home)
	sender := surface.Session{ID: "sender", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusIdle, Source: "vscode", Transport: "desktop"}
	if err := r.RecordObservedSession(sender); err != nil {
		t.Fatal(err)
	}
	t.Setenv("AGENTHAIL_SESSION_ID", sender.ID)
	output, err := captureStdout(t, func() error {
		return app.Run([]string{"send", "--json", "--no-queue", "claude:" + originalConversation, "right now"})
	})
	var receipt struct {
		Evidence string `json:"evidence"`
	}
	if err != nil || json.Unmarshal([]byte(output), &receipt) != nil || receipt.Evidence != string(surface.EvidenceTransportAccepted) {
		t.Fatalf("a busy socket Claude takes a --no-queue send over its socket: output=%q err=%v", output, err)
	}
	if len(peers.Sends()) != 1 || posts.count("right now") != 0 || r.QueueCount(originalConversation) != 0 {
		t.Fatalf("sends=%d steered=%d queued=%d, want one socket send and neither of the others", len(peers.Sends()), posts.count("right now"), r.QueueCount(originalConversation))
	}
}

func TestAnAgentsSteerToABusyClaudeSessionItDoesNotLeadGoesOverItsSocket(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	app, r, fixture, posts := liveClaudeApp(t)
	fixture.Listen()
	fixture.Transcript(originalConversation, fixture.Home)
	fixture.RecordStatus(originalConversation, fixture.Home, liveBridge, "busy", "", time.Now())
	peers := claudetest.ListenPeerManager(t, fixture.Home)
	worker := surface.Session{ID: "worker", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusBusy, Source: "vscode", Transport: "desktop"}
	if err := r.RecordObservedSession(worker); err != nil {
		t.Fatal(err)
	}
	t.Setenv("AGENTHAIL_SESSION_ID", worker.ID)
	output, err := captureStdout(t, func() error {
		return app.Run([]string{"steer", "claude:" + originalConversation, "change course"})
	})
	if err != nil || !strings.Contains(output, "not steered") {
		t.Fatalf("an agent's steer to a busy socket Claude must say it was not steered: output=%q err=%v", output, err)
	}
	if len(peers.Sends()) != 1 || posts.count("change course") != 0 || r.QueueCount(originalConversation) != 0 {
		t.Fatalf("sends=%d steered=%d queued=%d, want the agent's words over the socket only, never as the session's own turn", len(peers.Sends()), posts.count("change course"), r.QueueCount(originalConversation))
	}
}

func TestQueueToABusyClaudeSessionRecordsAnExplicitQueue(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	app, r, fixture, posts := liveClaudeApp(t)
	fixture.Listen()
	fixture.Transcript(originalConversation, fixture.Home)
	fixture.RecordStatus(originalConversation, fixture.Home, liveBridge, "busy", "", time.Now())
	peers := claudetest.ListenPeerManager(t, fixture.Home)
	if _, err := captureStdout(t, func() error {
		return app.Run([]string{"queue", "claude:" + originalConversation, "after the turn"})
	}); err != nil {
		t.Fatal(err)
	}
	rows, err := r.ListQueue(false, nil)
	if err != nil || len(rows) != 1 || rows[0].Message != "after the turn" || rows[0].BusyDelivery != "queue" {
		t.Fatalf("rows=%+v err=%v, want one explicit queue", rows, err)
	}
	if len(peers.Sends()) != 0 || posts.count("after the turn") != 0 {
		t.Fatalf("sends=%+v posts=%d, want the message held", peers.Sends(), posts.count("after the turn"))
	}
}

func TestAReplySendFromThePersonsTerminalToABridgedSocketClaudeIsTheirTurn(t *testing.T) {
	t.Setenv("HOME", t.TempDir())
	app, r, fixture, posts := liveClaudeApp(t)
	fixture.Listen()
	fixture.Transcript(originalConversation, fixture.Home)
	fixture.RecordStatus(originalConversation, fixture.Home, liveBridge, "idle", "", time.Now())
	peers := claudetest.ListenPeerManager(t, fixture.Home)
	_, err := captureStdout(t, func() error {
		return app.Run([]string{"send", "claude:" + originalConversation, "from my terminal", "--reply", "--timeout", "300ms"})
	})
	if errors.Is(err, errTerminalPeerTurns) || posts.count("from my terminal") != 1 || len(peers.Sends()) != 0 {
		t.Fatalf("err=%v posted=%d socket=%d, want the person's turn over the bridge", err, posts.count("from my terminal"), len(peers.Sends()))
	}

	agent := surface.Session{ID: "sender", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusIdle, Source: "vscode", Transport: "desktop"}
	if err := r.RecordObservedSession(agent); err != nil {
		t.Fatal(err)
	}
	t.Setenv("AGENTHAIL_SESSION_ID", agent.ID)
	err = app.Run([]string{"send", "claude:" + originalConversation, "from an agent", "--reply"})
	if !errors.Is(err, errTerminalPeerTurns) || posts.count("from an agent") != 0 || len(peers.Sends()) != 0 {
		t.Fatalf("err=%v, want an agent's reply send refused before sending", err)
	}
}
