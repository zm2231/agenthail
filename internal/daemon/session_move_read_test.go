package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/claudesurface"
	"github.com/zm2231/agenthail/internal/testkit"
)

func TestAMovedSessionReadsItsTranscriptAfterEveryMove(t *testing.T) {
	briefPageHolds(t)
	a, b, _ := moveMesh(t, nil)
	if _, err := a.reg.AddProject(registry.ProjectRecord{ID: "project-widget", WorkspaceRoot: a.host.Cwd, Title: "widget", Added: true}, ""); err != nil {
		t.Fatal(err)
	}
	session := startMovable(t, a)
	names := map[*moveNode]string{a: "a", b: "b"}
	passes(a)
	readsAfterMove(t, a, "a", session.ID, 0)
	from, to := a, b
	for move := 1; move <= 4; move++ {
		if _, err := from.daemon.moveSession(context.Background(), sessionMoveRequest{SessionID: session.ID, Host: names[to]}); err != nil {
			t.Fatalf("move %d: %v", move, err)
		}
		testkit.Eventually(t, "the journal "+names[from]+" kept to note the transcript leaving", 10*time.Second, func() bool {
			return sourceErrors(t, from, session.ID) > 0
		})
		passes(to)
		idleOn(t, to, session.ID)
		readsAfterMove(t, to, names[to], session.ID, move)
		from, to = to, from
	}
}

func TestASessionMovedBetweenAccountsReadsItsTranscriptAfterEveryMove(t *testing.T) {
	briefPageHolds(t)
	node, _, _ := rootMoveNode(t)
	session := startMovable(t, node)
	passes(node)
	readsAfterMove(t, node, "its host", session.ID, 0)
	for move, root := range []string{"work", "default", "work"} {
		noted := sourceErrors(t, node, session.ID)
		if _, err := node.daemon.moveSessionToRoot(context.Background(), sessionMoveRequest{SessionID: session.ID, Root: root}); err != nil {
			t.Fatalf("move %d to %s: %v", move+1, root, err)
		}
		testkit.Eventually(t, "the journal to note the transcript leaving its account", 10*time.Second, func() bool {
			return sourceErrors(t, node, session.ID) > noted
		})
		passes(node)
		idleOn(t, node, session.ID)
		readsAfterMove(t, node, "its host", session.ID, move+1)
	}
}

func TestASourceHeldWithARecordReadBeforeAnAccountMoveReadsTheMovedTranscript(t *testing.T) {
	briefPageHolds(t)
	node, _, _ := rootMoveNode(t)
	session := startMovable(t, node)
	passes(node)
	readsAfterMove(t, node, "its host", session.ID, 0)
	before, err := node.reg.Session(session.ID)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := node.daemon.moveSessionToRoot(context.Background(), sessionMoveRequest{SessionID: session.ID, Root: "work"}); err != nil {
		t.Fatal(err)
	}
	node.daemon.setSessionSourceHold(before, true, liveSessionHolder)
	idleOn(t, node, session.ID)
	readsAfterMove(t, node, "its host", session.ID, 1)
}

func TestASessionWhoseMoveToAnotherAccountFailsReadsItsTranscriptAgain(t *testing.T) {
	briefPageHolds(t)
	var allow func()
	node, _, _ := rootMoveNodeThrough(t, func(claude *claudesurface.Claude) surface.Surface {
		return refusedRootResume{Claude: claude, allow: func() { allow() }}
	})
	session := startMovable(t, node)
	allow = func() { _ = os.Remove(filepath.Join(node.host.ClaudeDir, "refuse-"+session.ID)) }
	passes(node)
	readsAfterMove(t, node, "its host", session.ID, 0)
	noted := sourceErrors(t, node, session.ID)
	node.host.Refuse(t, session.ID, "not under this account")
	var refused MoveRefusedError
	if _, err := node.daemon.moveSessionToRoot(context.Background(), sessionMoveRequest{SessionID: session.ID, Root: "work"}); !errors.As(err, &refused) {
		t.Fatalf("a move whose resume is refused answered %v", err)
	}
	testkit.Eventually(t, "the journal to note the transcript leaving its account", 10*time.Second, func() bool {
		return sourceErrors(t, node, session.ID) > noted
	})
	passes(node)
	idleOn(t, node, session.ID)
	readsAfterMove(t, node, "its host", session.ID, 1)
}

// refusedRootResume lifts the refusal of the session's resume once its move
// returns, so the session starts again under its own account.
type refusedRootResume struct {
	*claudesurface.Claude
	allow func()
}

func (r refusedRootResume) MoveToRoot(ctx context.Context, out *surface.MoveOut, moveID, root string) (*surface.Session, error) {
	defer r.allow()
	return r.Claude.MoveToRoot(ctx, out, moveID, root)
}

func TestASessionWhoseMoveIsRefusedReadsItsTranscriptAgain(t *testing.T) {
	briefPageHolds(t)
	steps := map[string]*heldStep{"prepare": {}, "transfer": {refuse: true}}
	a, _, _ := moveMesh(t, map[string]func(http.Handler) http.Handler{"b": holdSteps(steps)})
	releaseSteps(t, steps["prepare"], steps["transfer"])
	session := startMovable(t, a)
	passes(a)
	readsAfterMove(t, a, "a", session.ID, 0)
	done := make(chan error, 1)
	go func() {
		_, err := a.daemon.moveSession(context.Background(), sessionMoveRequest{SessionID: session.ID, Host: "b"})
		done <- err
	}()
	reachStep(t, steps["prepare"], "prepare")
	steps["prepare"].release()
	reachStep(t, steps["transfer"], "transfer")
	testkit.Eventually(t, "the journal to note the transcript leaving", 10*time.Second, func() bool {
		return sourceErrors(t, a, session.ID) > 0
	})
	steps["transfer"].release()
	if err := <-done; err == nil {
		t.Fatal("b took a move it refuses")
	}
	passes(a)
	idleOn(t, a, session.ID)
	readsAfterMove(t, a, "a", session.ID, 1)
}

func readsAfterMove(t *testing.T, node *moveNode, name, id string, move int) {
	t.Helper()
	readError, exchanges := sessionPage(t, node, id)
	for deadline := time.Now().Add(10 * time.Second); (readError != "" || exchanges == 0) && time.Now().Before(deadline); readError, exchanges = sessionPage(t, node, id) {
		time.Sleep(100 * time.Millisecond)
	}
	if readError != "" || exchanges == 0 {
		t.Fatalf("after move %d the idle session's page on %s reads error %q with %d exchanges", move, name, readError, exchanges)
	}
	moved, err := node.reg.Session(id)
	if err != nil {
		t.Fatal(err)
	}
	time.Sleep(2 * sessionPageHandoffGrace)
	answer := fmt.Sprintf("answer %d", 100+move)
	appendToFile(t, moved.Transcript, claudeTurns(id, 100+move, 100+move))
	for deadline := time.Now().Add(5 * time.Second); !journalHolds(t, node.daemon, id, answer); time.Sleep(20 * time.Millisecond) {
		if time.Now().After(deadline) {
			t.Fatalf("after move %d, with nothing reading it, the journal on %s never followed a turn its transcript gained", move, name)
		}
	}
}

// briefPageHolds lets a page read's hold on a session's source lapse at once,
// so only the hold of a live session keeps its journal following.
func briefPageHolds(t *testing.T) {
	previous := sessionPageHandoffGrace
	sessionPageHandoffGrace = 10 * time.Millisecond
	t.Cleanup(func() { sessionPageHandoffGrace = previous })
}

func sessionPage(t *testing.T, node *moveNode, id string) (string, int) {
	t.Helper()
	response := node.request(t, http.MethodGet, "/api/v1/session?id="+url.QueryEscape(id), nil)
	var page struct {
		ReadError     string `json:"readError"`
		ExchangeCount int    `json:"exchangeCount"`
	}
	if response.Code != http.StatusOK || json.Unmarshal(response.Body.Bytes(), &page) != nil {
		t.Fatalf("GET session answered %d %s", response.Code, response.Body.String())
	}
	return page.ReadError, page.ExchangeCount
}

func sourceErrors(t *testing.T, node *moveNode, id string) int {
	t.Helper()
	page, err := node.reg.ReadSessionJournalPage(id, 0, 200)
	if err != nil {
		t.Fatal(err)
	}
	found := 0
	for _, entry := range page.Entries {
		if entry.Kind == "source-error" {
			found++
		}
	}
	return found
}

func journalHolds(t *testing.T, d *Daemon, sessionID, text string) bool {
	t.Helper()
	page, err := d.readJournalPage(sessionID, 0, 5)
	if err != nil {
		t.Fatal(err)
	}
	items, err := json.Marshal(page.Items)
	if err != nil {
		t.Fatal(err)
	}
	return strings.Contains(string(items), text)
}
