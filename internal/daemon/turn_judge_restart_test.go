package daemon

import (
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/registry/registrytest"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/testkit"
)

func TestAJudgmentADaemonStopCutShortIsJudgedWhenTheDaemonRunsAgain(t *testing.T) {
	home := t.TempDir()
	t.Setenv("HOME", home)
	stub := &judgeStub{hold: make(chan struct{}), state: turnWaitingPerson}
	server := httptest.NewServer(http.HandlerFunc(stub.serve))
	t.Cleanup(server.Close)
	if err := os.MkdirAll(filepath.Join(home, ".agenthail"), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(home, ".agenthail", "config.json"), []byte(fmt.Sprintf(`{"turnJudge": {"url": %q, "model": "d1-3b"}}`, server.URL)), 0o600); err != nil {
		t.Fatal(err)
	}
	store, err := registry.Open(registrytest.Path(t))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { store.Close() })
	var sessions []surface.Session
	for i := range turnJudgeWorkers + 1 {
		session := surface.Session{ID: fmt.Sprintf("asker-%d", i), Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexAppServer, Status: surface.StatusIdle}
		if err := store.RecordObservedSession(session); err != nil {
			t.Fatal(err)
		}
		if err := store.SaveRuntimeState(session.ID, surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "turn-1"}); err != nil {
			t.Fatal(err)
		}
		sessions = append(sessions, session)
	}
	judged := func(sessionID string) registry.TurnJudgment {
		t.Helper()
		judgments, err := store.TurnJudgments(sessionID, 1)
		if err != nil || len(judgments) != 1 {
			t.Fatalf("%s has judgments %+v (%v)", sessionID, judgments, err)
		}
		return judgments[0]
	}
	useStub := func(d *Daemon) { d.judge.http = server.Client() }
	reply := "I compared both rollouts.\n\nShould I ship it to everyone, or only the beta group?"

	first, stop := runDaemonWith(t, store, useStub)
	for i := range sessions {
		first.daemon.queueTurnJudgment(nil, &sessions[i], "turn-1", reply, nil)
	}
	testkit.Eventually(t, "an attempt in flight on every worker", 5*time.Second, func() bool { return len(stub.asked()) == turnJudgeWorkers })
	stop()
	for _, session := range sessions {
		if j := judged(session.ID); j.Error != turnJudgeStopped || j.Attempts != 0 {
			t.Fatalf("a stopped daemon kept %+v", j)
		}
	}

	stub.mu.Lock()
	stub.hold = nil
	stub.mu.Unlock()
	runDaemonWith(t, store, useStub)
	testkit.Eventually(t, "every judgment after the restart", 5*time.Second, func() bool {
		for _, session := range sessions {
			if judged(session.ID).State != turnWaitingPerson {
				return false
			}
		}
		return true
	})
	for _, session := range sessions {
		if j := judged(session.ID); j.Attempts != 1 || j.Error != "" {
			t.Fatalf("judgment = %+v, want the first attempt that answered", j)
		}
	}
	if last := stub.asked()[len(stub.asked())-1]; last.state["full_reply"] != reply {
		t.Fatalf("the restarted daemon asked %+v, want the whole reply kept from the turn", last)
	}
	if unjudged, err := store.UnjudgedTurns(4); err != nil || len(unjudged) != 0 {
		t.Fatalf("the judged turn is still unjudged: %+v (%v)", unjudged, err)
	}
}
