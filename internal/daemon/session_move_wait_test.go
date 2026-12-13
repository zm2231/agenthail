package daemon

import (
	"context"
	"encoding/json"
	"net/http"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/zm2231/agenthail/internal/claudehost"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/testkit"
)

func startBackgroundTask(t *testing.T, node *moveNode, session string, ms int) {
	t.Helper()
	client := claudehost.NewClient(node.host.Home)
	before := len(node.host.Turns(t, session))
	if _, err := client.Send(context.Background(), claudehost.SendRequest{SessionID: session, UUID: uuid.NewString(), Text: "BACKGROUND " + strconv.Itoa(ms)}); err != nil {
		t.Fatal(err)
	}
	testkit.Eventually(t, "the turn that starts the task", 15*time.Second, func() bool { return len(node.host.Turns(t, session)) == before+1 })
	testkit.Eventually(t, "the turn to end with the task running", 15*time.Second, func() bool { return hostState(t, client, session) == "idle" })
	listed := hostedSession(t, node.claude, session)
	testkit.Eventually(t, "the task to show", 15*time.Second, func() bool {
		reason, err := node.claude.MoveBusy(context.Background(), &listed)
		return err == nil && reason == "a background task is running"
	})
}

func waitingMoveOf(t *testing.T, node *moveNode, session string) registry.SessionMove {
	t.Helper()
	moves, err := node.reg.SessionMoves(true)
	if err != nil {
		t.Fatal(err)
	}
	for _, move := range moves {
		if move.Conversation == session {
			return move
		}
	}
	t.Fatalf("no unfinished move of %s in %+v", session, moves)
	return registry.SessionMove{}
}

func TestAMoveOfASessionWithABackgroundTaskWaitsInTheDaemonAndRunsWhenTheTaskEnds(t *testing.T) {
	node, second, _ := rootMoveNode(t)
	session := startMovable(t, node)
	startBackgroundTask(t, node, session.ID, 4000)

	response := node.request(t, http.MethodPost, "/api/v1/session-moves", map[string]any{"sessionId": session.ID, "root": "work"})
	var answer struct {
		Pending bool                 `json:"pending"`
		Busy    string               `json:"busy"`
		Move    registry.SessionMove `json:"move"`
	}
	if err := json.Unmarshal(response.Body.Bytes(), &answer); err != nil || response.Code != http.StatusAccepted || !answer.Pending || answer.Busy != "a background task is running" {
		t.Fatalf("status=%d body=%s", response.Code, response.Body)
	}
	if waiting := waitingMoveOf(t, node, session.ID); waiting.ID != answer.Move.ID || waiting.State != registry.MoveWaiting {
		t.Fatalf("move list shows %+v, want the waiting move %s", waiting, answer.Move.ID)
	}
	if reason, err := node.reg.SessionMoveRefusal(session.ID, false); err != nil || reason != "" {
		t.Fatalf("a waiting move holds the session: %q %v", reason, err)
	}
	if again := node.request(t, http.MethodPost, "/api/v1/session-moves", map[string]any{"sessionId": session.ID, "root": "work"}); again.Code != http.StatusConflict || !strings.Contains(again.Body.String(), answer.Move.ID) {
		t.Fatalf("a second move of the session answered %d %s", again.Code, again.Body)
	}
	if transcriptUnder(second, session.ID) != "" {
		t.Fatal("the session moved while its background task ran")
	}

	testkit.Eventually(t, "the session to move once its task ended", 30*time.Second, func() bool {
		return transcriptUnder(second, session.ID) != ""
	})
	testkit.Eventually(t, "the waiting move to finish as itself", 10*time.Second, func() bool {
		move, err := node.reg.SessionMove(answer.Move.ID)
		return err == nil && move.State == registry.MoveDone
	})
	if moves, _ := node.reg.SessionMoves(false); len(moves) != 1 {
		t.Fatalf("moves=%+v, want the one waiting move", moves)
	}
}

func TestAWaitingMoveEndsAtItsDeadlineOrWhenCancelledAndTheSessionStays(t *testing.T) {
	node, second, _ := rootMoveNode(t)
	session := startMovable(t, node)
	startBackgroundTask(t, node, session.ID, 60000)

	response := node.request(t, http.MethodPost, "/api/v1/session-moves", map[string]any{"sessionId": session.ID, "root": "work", "waitSeconds": 1})
	if response.Code != http.StatusAccepted {
		t.Fatalf("status=%d body=%s", response.Code, response.Body)
	}
	expired := waitingMoveOf(t, node, session.ID)
	testkit.Eventually(t, "the move to give up at its deadline", 15*time.Second, func() bool {
		move, err := node.reg.SessionMove(expired.ID)
		return err == nil && move.State == registry.MoveFailed && strings.Contains(move.Detail, "a background task is running")
	})
	history, err := node.reg.ListHistory(20, session.ID)
	if err != nil || len(history) == 0 || !strings.Contains(history[0].Result, "did not move to account work") {
		t.Fatalf("history=%+v err=%v", history, err)
	}

	if response := node.request(t, http.MethodPost, "/api/v1/session-moves", map[string]any{"sessionId": session.ID, "root": "work"}); response.Code != http.StatusAccepted {
		t.Fatalf("status=%d body=%s", response.Code, response.Body)
	}
	waiting := waitingMoveOf(t, node, session.ID)
	if cancel := node.request(t, http.MethodDelete, "/api/v1/session-moves?id="+waiting.ID, nil); cancel.Code != http.StatusOK {
		t.Fatalf("cancel answered %d %s", cancel.Code, cancel.Body)
	}
	if move, _ := node.reg.SessionMove(waiting.ID); move.State != registry.MoveFailed || move.Detail != "cancelled" {
		t.Fatalf("a cancelled move is %+v", move)
	}
	if again := node.request(t, http.MethodDelete, "/api/v1/session-moves?id="+waiting.ID, nil); again.Code != http.StatusConflict {
		t.Fatalf("cancelling a finished move answered %d %s", again.Code, again.Body)
	}
	if transcriptUnder(second, session.ID) != "" {
		t.Fatal("a move that gave up still moved the session")
	}
}

func TestAMoveLeftWaitingByAStoppedDaemonRunsWhenTheNextOneStarts(t *testing.T) {
	node, second, _ := rootMoveNode(t)
	session := startMovable(t, node)
	request, err := json.Marshal(waitingMoveRequest{Root: "work", Deadline: time.Now().Add(time.Hour)})
	if err != nil {
		t.Fatal(err)
	}
	id := uuid.NewString()
	if err := node.reg.QueueMoveOut(id, session.ID, node.daemon.hostIdentity().ID, request, "waiting: a turn is running"); err != nil {
		t.Fatal(err)
	}
	node.daemon.resumeWaitingMoves()
	testkit.Eventually(t, "the waiting move to run", 30*time.Second, func() bool {
		move, err := node.reg.SessionMove(id)
		return err == nil && move.State == registry.MoveDone && transcriptUnder(second, session.ID) != ""
	})
}
