package registry

import (
	"encoding/json"
	"os"
	"path/filepath"
	"testing"

	"github.com/zm2231/agenthail/internal/surface"
)

func registryWithAHostSession(t *testing.T) *Registry {
	t.Helper()
	r := openTestRegistry(t)
	hostID := "h0123456789ab"
	if _, err := r.AddHost(PairedHost{ID: hostID, Name: "server", Endpoint: "https://server.example.ts.net:7412", Address: "100.64.0.2", Token: "ahd_secret"}); err != nil {
		t.Fatal(err)
	}
	entity := hostID + "::remote-thread"
	row := HostCatalogRow{Session: surface.Session{ID: "remote-thread", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Name: "remote work"}, EntityID: entity, Projection: json.RawMessage(`{"id":"` + entity + `"}`)}
	if _, _, err := r.ApplyHostCatalogRow(hostID, row); err != nil {
		t.Fatal(err)
	}
	return r
}

func TestHoldingASendForAHostTouchesItsChangeSignal(t *testing.T) {
	r := registryWithAHostSession(t)
	path, err := r.ChangeSignal(ChangeHostDeliveries)
	if err != nil {
		t.Fatal(err)
	}
	if data, err := os.ReadFile(path); err != nil || len(data) != 0 {
		t.Fatalf("new signal=%q err=%v", data, err)
	}
	if _, err := r.QueueHostDelivery("remote-thread", "held", "key-held", []byte(`{"action":"send"}`), false, "", 0); err != nil {
		t.Fatal(err)
	}
	if data, err := os.ReadFile(path); err != nil || len(data) == 0 {
		t.Fatalf("signal after a held send=%q err=%v", data, err)
	}
}

func TestASignalThatCannotBeWrittenNeverFailsTheSendItSignals(t *testing.T) {
	r := registryWithAHostSession(t)
	if err := os.WriteFile(filepath.Join(filepath.Dir(r.Path()), "changes"), []byte("not a directory"), 0o600); err != nil {
		t.Fatal(err)
	}
	if _, err := r.QueueHostDelivery("remote-thread", "held", "key-held", []byte(`{"action":"send"}`), false, "", 0); err != nil {
		t.Fatalf("held send failed with its signal unwritable: %v", err)
	}
	if held, err := r.HostDeliveries("h0123456789ab"); err != nil || len(held) != 1 {
		t.Fatalf("held=%+v err=%v", held, err)
	}
}

func TestRetryingADeadHostSendTouchesItsChangeSignalAndALocalOneDoesNot(t *testing.T) {
	r := registryWithAHostSession(t)
	path, err := r.ChangeSignal(ChangeHostDeliveries)
	if err != nil {
		t.Fatal(err)
	}
	held, err := r.QueueHostDelivery("remote-thread", "held", "key-held", []byte(`{"action":"send"}`), false, "", 0)
	if err != nil {
		t.Fatal(err)
	}
	if err := r.RecordObservedSession(surface.Session{ID: "local-thread", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI}); err != nil {
		t.Fatal(err)
	}
	local, err := r.QueueMessageWithKey("local-thread", "local", "key-local")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := r.db.Exec(`UPDATE message_queue SET status='dead' WHERE id IN (?,?)`, held, local); err != nil {
		t.Fatal(err)
	}
	for _, test := range []struct {
		name    string
		id      int64
		touched bool
	}{{"local", local, false}, {"host", held, true}} {
		if err := os.WriteFile(path, nil, 0o600); err != nil {
			t.Fatal(err)
		}
		if err := r.RetryMessage(test.id); err != nil {
			t.Fatalf("%s retry: %v", test.name, err)
		}
		if data, err := os.ReadFile(path); err != nil || (len(data) > 0) != test.touched {
			t.Fatalf("%s retry signal=%q err=%v, want touched=%v", test.name, data, err, test.touched)
		}
	}
}

func TestASessionStartingATurnTouchesTheTurnSignalAndACompactionDoesNot(t *testing.T) {
	r := openTestRegistry(t)
	if err := r.RecordObservedSession(surface.Session{ID: "worker", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeHost}); err != nil {
		t.Fatal(err)
	}
	path, err := r.ChangeSignal(ChangeTurns)
	if err != nil {
		t.Fatal(err)
	}
	touched := func() bool {
		t.Helper()
		info, err := os.Stat(path)
		if err != nil {
			t.Fatal(err)
		}
		if info.Size() == 0 {
			return false
		}
		if err := os.Truncate(path, 0); err != nil {
			t.Fatal(err)
		}
		return true
	}
	for _, step := range []struct {
		name   string
		save   func() error
		signal bool
	}{
		{"seen idle", func() error {
			return r.SaveRuntimeState("worker", surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "turn-1"})
		}, false},
		{"compacting between turns", func() error {
			return r.SaveRuntimeState("worker", surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: surface.CompactTurnID, CompletedTurnID: "turn-1"})
		}, false},
		{"seen running a turn", func() error {
			return r.SaveRuntimeState("worker", surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "turn-2", CompletedTurnID: "turn-1"})
		}, true},
		{"seen running it again", func() error {
			return r.SaveRuntimeState("worker", surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "turn-2", CompletedTurnID: "turn-1"})
		}, false},
		{"handed a delivery", func() error { return r.MarkDeliveryStarted("worker", "turn-3", "") }, true},
	} {
		if err := step.save(); err != nil {
			t.Fatal(err)
		}
		if got := touched(); got != step.signal {
			t.Fatalf("%s: turn signal touched=%v, want %v", step.name, got, step.signal)
		}
	}
}
