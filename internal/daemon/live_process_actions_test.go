package daemon

import (
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/zm2231/agenthail/internal/claudehost/claudehosttest"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/claudesurface"
	"github.com/zm2231/agenthail/internal/testkit"
)

type liveHostSession struct {
	fixture *claudehosttest.Fixture
	id      string
	handler http.Handler
	phone   string
	record  string
}

func startLiveHostSession(t *testing.T) liveHostSession {
	t.Helper()
	fixture := claudehosttest.New(t, "")
	client := fixture.Start(t)
	id := uuid.NewString()
	fixture.Open(t, client, id)
	claude := claudesurface.NewClaude(nil, fixture.Home)
	session := hostedSession(t, claude, id)
	r := hostRegistry(t)
	if err := r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	d := newTestDaemon(t, r, []surface.Surface{claude})
	return liveHostSession{
		fixture: fixture,
		id:      id,
		handler: dashboardRouter(d),
		phone:   deviceToken(t, r, "Phone", "read", "control"),
		record:  filepath.Join(fixture.Home, ".claude", "sessions", strconv.Itoa(session.PID)+".json"),
	}
}

func (s liveHostSession) act(t *testing.T, body map[string]any) {
	t.Helper()
	body["sessionId"] = s.id
	if response := apiCall(t, s.handler, http.MethodPost, "/api/v1/actions", s.phone, body); response.Code != http.StatusOK {
		t.Fatalf("%s status=%d body=%s", body["action"], response.Code, response.Body.String())
	}
}

// emptyRecordAt waits until the session's record shows status, then leaves
// it empty, as Claude does for a moment while it rewrites the record.
func (s liveHostSession) emptyRecordAt(t *testing.T, status string) {
	t.Helper()
	testkit.Eventually(t, "the record showing "+status, 15*time.Second, func() bool {
		data, err := os.ReadFile(s.record)
		var fields map[string]any
		return err == nil && json.Unmarshal(data, &fields) == nil && fields["status"] == status
	})
	if err := os.WriteFile(s.record, nil, 0o600); err != nil {
		t.Fatal(err)
	}
}

func (s liveHostSession) awaitTurn(t *testing.T, what string, match func(claudehosttest.Turn) bool) {
	t.Helper()
	testkit.Eventually(t, what, 15*time.Second, func() bool { return slices.ContainsFunc(s.fixture.Turns(t, s.id), match) })
}

func TestAPhoneStopsATurnWhileItsClaudeRewritesItsSessionRecord(t *testing.T) {
	s := startLiveHostSession(t)
	s.act(t, map[string]any{"action": "send", "message": "SLOW 30000", "author": "person"})
	s.emptyRecordAt(t, "busy")

	s.act(t, map[string]any{"action": "interrupt"})
	s.awaitTurn(t, "the stopped turn", func(turn claudehosttest.Turn) bool { return turn.Reply == "interrupted" })
}

func TestAPhoneSteersARunningTurnWhileItsClaudeRewritesItsSessionRecord(t *testing.T) {
	s := startLiveHostSession(t)
	s.act(t, map[string]any{"action": "send", "message": "SLOW 2000", "author": "person"})
	s.emptyRecordAt(t, "busy")

	s.act(t, map[string]any{"action": "steer", "message": "and check the tests", "author": "person"})
	s.awaitTurn(t, "the steer", func(turn claudehosttest.Turn) bool {
		return turn.Text == "and check the tests" && turn.Priority == "now"
	})
}

func TestAPhoneChangesASessionsModelWhileItsClaudeRewritesItsSessionRecord(t *testing.T) {
	s := startLiveHostSession(t)
	s.emptyRecordAt(t, "idle")

	s.act(t, map[string]any{"action": "model", "model": "opus"})
}

func TestAPhoneChangesASessionsPermissionModeWhileItsClaudeRewritesItsSessionRecord(t *testing.T) {
	s := startLiveHostSession(t)
	s.emptyRecordAt(t, "idle")

	s.act(t, map[string]any{"action": "permission-mode", "permissionMode": "plan"})
}

func TestAPhoneStopOnceTheTurnEndedIsRefusedNamingTheBackgroundAgentThatKeepsRunning(t *testing.T) {
	s := startLiveHostSession(t)
	s.act(t, map[string]any{"action": "send", "message": "AGENT 60000", "author": "person"})
	s.awaitTurn(t, "the turn that starts the agent", func(turn claudehosttest.Turn) bool { return turn.Reply == "agent:60000" })

	var response *httptest.ResponseRecorder
	testkit.Eventually(t, "the stop to be refused once the turn ended", 15*time.Second, func() bool {
		response = apiCall(t, s.handler, http.MethodPost, "/api/v1/actions", s.phone, map[string]any{"action": "interrupt", "sessionId": s.id})
		return response.Code == http.StatusConflict
	})
	var reply struct {
		Error struct{ Code, Message string } `json:"error"`
	}
	if err := json.Unmarshal(response.Body.Bytes(), &reply); err != nil || reply.Error.Code != "nothing_to_stop" || reply.Error.Message != "Nothing to stop; 1 background agent keeps running." {
		t.Fatalf("reply=%s err=%v", response.Body.String(), err)
	}
	if _, err := os.Stat(filepath.Join(s.fixture.ClaudeDir, "interrupts.jsonl")); !os.IsNotExist(err) {
		t.Fatalf("Claude was interrupted: %v", err)
	}

	s.act(t, map[string]any{"action": "send", "message": "SLOW 30000", "author": "person"})
	s.emptyRecordAt(t, "busy")
	s.act(t, map[string]any{"action": "interrupt"})
	s.awaitTurn(t, "the stopped turn", func(turn claudehosttest.Turn) bool { return turn.Reply == "interrupted" })
}
