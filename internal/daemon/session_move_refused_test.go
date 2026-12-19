package daemon

import (
	"context"
	"errors"
	"net/http"
	"os"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/claudehost"
	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/claudesurface/claudetest"
	"github.com/zm2231/agenthail/internal/testkit"
)

func hostedPID(t *testing.T, node *moveNode, conversation string) int {
	t.Helper()
	listing, err := claudehost.NewClient(node.host.Home).List(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	i := slices.IndexFunc(listing.Sessions, func(s claudehost.Session) bool { return s.SessionID == conversation })
	if i < 0 {
		return 0
	}
	return listing.Sessions[i].PID
}

func listedOn(t *testing.T, node *moveNode, owner, conversation string) bool {
	t.Helper()
	id := conversation
	if owner != "" {
		id = owner + "::" + conversation
	}
	for _, row := range node.snapshot(t).Sessions {
		if row.ID == id && row.UnavailableReason == "" && row.Status != surface.StatusOffline {
			return true
		}
	}
	return false
}

func TestAMoveTheTargetRefusesLeavesTheSessionRunningAndListedOnEveryHost(t *testing.T) {
	a, b, c := moveMesh(t, nil)
	session := startMovable(t, a)
	// Only a session in a's catalog makes the finished move tell c where it went.
	mirroredOn(t, c, a, mustHostID(t, a.federationNode), session.ID)
	if _, err := a.daemon.moveSession(context.Background(), sessionMoveRequest{SessionID: session.ID, Host: "b"}); err != nil {
		t.Fatal(err)
	}
	bID := mustHostID(t, b.federationNode)
	testkit.Eventually(t, "b to run the session", 15*time.Second, func() bool { return hostedPID(t, b, session.ID) > 0 })
	b.daemon.discoverCatalog(context.Background())
	testkit.Eventually(t, "c to hold the session as b's", 15*time.Second, func() bool {
		owner, _ := c.reg.SessionHost(session.ID)
		return owner == bID
	})
	pid := hostedPID(t, b, session.ID)
	pinnedAt, err := b.reg.PinSession(session.ID, time.Now())
	if err != nil {
		t.Fatal(err)
	}
	transcript := claudeTranscriptIn(t, b.host.Home, session.ID)
	// A row may not know its folder yet; the check still runs before the stop.
	row, err := b.reg.Session(session.ID)
	if err != nil {
		t.Fatal(err)
	}
	blank := *row
	blank.Cwd = ""
	if err := b.reg.UpdateSession(blank, registry.EditedSessionUpdate(*row, blank)); err != nil {
		t.Fatal(err)
	}

	_, err = b.daemon.moveSession(context.Background(), sessionMoveRequest{SessionID: session.ID, Host: "c"})
	var refused MoveRefusedError
	if !errors.As(err, &refused) || !strings.Contains(err.Error(), "c did not accept the move") || !strings.Contains(err.Error(), "no checkout") {
		t.Fatalf("err=%v", err)
	}
	if now := hostedPID(t, b, session.ID); now != pid {
		t.Fatalf("a refused move stopped the session on b: process %d, then %d", pid, now)
	}
	if owner, _ := b.reg.SessionHost(session.ID); owner != "" {
		t.Fatalf("a refused move changed the owner on b to %q", owner)
	}
	if kept, err := b.reg.SessionPinnedAt(session.ID); err != nil || !kept.Equal(pinnedAt) {
		t.Fatalf("a refused move dropped the pin: %v %v", kept, err)
	}
	if claudeTranscriptIn(t, b.host.Home, session.ID) != transcript {
		t.Fatal("a refused move took the transcript away")
	}
	if moves, _ := b.reg.SessionMoves(false); slices.ContainsFunc(moves, func(m registry.SessionMove) bool { return m.Role == "out" }) {
		t.Fatalf("a refused move was recorded on b: %+v", moves)
	}
	if moves, _ := c.reg.SessionMoves(false); len(moves) != 0 {
		t.Fatalf("a refused move was recorded on c: %+v", moves)
	}
	b.daemon.discoverCatalog(context.Background())
	testkit.Eventually(t, "every host to list the session as b's", 15*time.Second, func() bool {
		return listedOn(t, b, "", session.ID) && listedOn(t, a, bID, session.ID) && listedOn(t, c, bID, session.ID)
	})
	if owner, _ := c.reg.SessionHost(session.ID); owner != bID {
		t.Fatalf("c holds the session as %q's, want b's", owner)
	}
	if queued, err := b.reg.QueueMessageWithOptions(session.ID, "after the refusal", "key-after", surface.SendOptions{}); err != nil {
		t.Fatal(err)
	} else if item, err := b.reg.ClaimNextMessage(session.ID, time.Now()); err != nil || item == nil || item.ID != queued {
		t.Fatalf("a refused move kept the queue held: %+v err=%v", item, err)
	}
}

func TestATargetThatRefusesTheFilesItWasSentStartsTheSessionAgainOnTheSource(t *testing.T) {
	source, target := newMoveNodePair(t, func(next http.Handler) http.Handler {
		return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			if r.URL.Path == "/api/v1/session-move/transfer" {
				w.Header().Set(hosts.ResponseHeader, "1")
				writeAPIError(w, http.StatusConflict, "move_refused", "the files did not arrive whole")
				return
			}
			next.ServeHTTP(w, r)
		})
	})
	session := startMovable(t, source)
	transcript := claudeTranscriptIn(t, source.host.Home, session.ID)
	before, err := os.ReadFile(transcript)
	if err != nil {
		t.Fatal(err)
	}

	result, err := source.daemon.moveSession(context.Background(), sessionMoveRequest{SessionID: session.ID, Host: "server"})
	var refused MoveRefusedError
	if !errors.As(err, &refused) || !strings.Contains(err.Error(), "the files did not arrive whole") {
		t.Fatalf("err=%v", err)
	}
	if result.Move.State != registry.MoveFailed || result.Stopped != "host" {
		t.Fatalf("result=%+v", result)
	}
	if hostedPID(t, source, session.ID) == 0 {
		t.Fatal("the source did not start the session again")
	}
	if data, err := os.ReadFile(claudeTranscriptIn(t, source.host.Home, session.ID)); err != nil || !strings.HasPrefix(string(data), string(before)) {
		t.Fatalf("the transcript is not back on the source: %v", err)
	}
	if owner, _ := source.reg.SessionHost(session.ID); owner != "" {
		t.Fatalf("owner=%q", owner)
	}
	if _, err := target.reg.Session(session.ID); err == nil {
		t.Fatal("the target registered the session")
	}
	source.daemon.discoverCatalog(context.Background())
	testkit.Eventually(t, "the source to list the session", 15*time.Second, func() bool { return listedOn(t, source, "", session.ID) })
}

func TestAMoveToAHostWithoutTheCheckIsRefusedAtPrepareAndTheSessionStartsAgain(t *testing.T) {
	source, target := newMoveNodePair(t, func(next http.Handler) http.Handler {
		return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			if r.URL.Path == "/api/v1/session-move/check" {
				w.Header().Set(hosts.ResponseHeader, "1")
				http.NotFound(w, r)
				return
			}
			next.ServeHTTP(w, r)
		})
	})
	session := startMovable(t, source)
	if _, err := target.reg.RemoveProject("project-widget", ""); err != nil {
		t.Fatal(err)
	}

	result, err := source.daemon.moveSession(context.Background(), sessionMoveRequest{SessionID: session.ID, Host: "server"})
	var refused MoveRefusedError
	if !errors.As(err, &refused) || !strings.Contains(err.Error(), "server did not accept the move") || !strings.Contains(err.Error(), "no checkout") {
		t.Fatalf("err=%v", err)
	}
	if result.Move.State != registry.MoveFailed || result.Stopped != "host" {
		t.Fatalf("result=%+v", result)
	}
	if hostedPID(t, source, session.ID) == 0 {
		t.Fatal("the source did not start the session again")
	}
	if owner, _ := source.reg.SessionHost(session.ID); owner != "" {
		t.Fatalf("owner=%q", owner)
	}
	source.daemon.discoverCatalog(context.Background())
	testkit.Eventually(t, "the source to list the session", 15*time.Second, func() bool { return listedOn(t, source, "", session.ID) })
}

func newMoveNodePair(t *testing.T, wrap func(http.Handler) http.Handler) (*moveNode, *moveNode) {
	t.Helper()
	t.Setenv("HOME", t.TempDir())
	t.Setenv("CLAUDE_CONFIG_DIR", "")
	claudetest.New(t)
	source, target := newMoveNode(t), newMoveNode(t)
	target.handler = wrap(target.handler)
	pairMoveNodes(t, source, target)
	return source, target
}
