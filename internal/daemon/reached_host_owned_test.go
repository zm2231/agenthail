package daemon

import (
	"context"
	"encoding/json"
	"net/http"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/signin"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/registry/registrytest"
	"github.com/zm2231/agenthail/internal/surface"
	"github.com/zm2231/agenthail/internal/surface/claudesurface"
	"github.com/zm2231/agenthail/internal/surface/claudesurface/claudetest"
	"github.com/zm2231/agenthail/internal/testkit"
)

// reachedRemoteID is a conversation that was copied to a paired host and is
// mirrored from there, so the same id names a local transcript and a
// host-owned row.
const reachedRemoteID = "3d1c8e52-6a0f-4b8e-9f7d-2a51c0e4b7a1"

// conversationMovingClaude is the real Claude adapter whose send reports the session under the conversation a paired host owns.
type conversationMovingClaude struct {
	*claudesurface.Claude
	to string
}

func (c *conversationMovingClaude) Send(ctx context.Context, sess *surface.Session, message string) (*surface.SendResult, error) {
	result, err := c.Claude.Send(ctx, sess, message)
	sess.ID = c.to
	return result, err
}

func (c *conversationMovingClaude) SendAgenthailTurn(ctx context.Context, sess *surface.Session, message string) (*surface.SendResult, error) {
	result, err := c.Claude.SendAgenthailTurn(ctx, sess, message)
	sess.ID = c.to
	return result, err
}

func pairVpsOwning(t *testing.T, r *registry.Registry, sessionID string) string {
	t.Helper()
	hostID := "h0123456789ab"
	if _, err := r.AddHost(registry.PairedHost{ID: hostID, Name: "vps", Endpoint: "https://vps.example.ts.net:7412", Address: "100.64.0.2", Token: "ahd_secret"}); err != nil {
		t.Fatal(err)
	}
	entity := hostID + "::" + sessionID
	if _, _, err := r.ApplyHostCatalogRow(hostID, registry.HostCatalogRow{Session: surface.Session{ID: sessionID, Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI, Name: "remote"}, EntityID: entity, Projection: json.RawMessage(`{"id":"` + entity + `"}`)}); err != nil {
		t.Fatal(err)
	}
	return hostID
}

// newReachedHostOwnedFixture makes the ended local session come back under
// the conversation id a paired host already owns.
func newReachedHostOwnedFixture(t *testing.T) (*orphanFixture, string) {
	t.Helper()
	f := newOrphanFixture(t)
	hostID := pairVpsOwning(t, f.r, reachedRemoteID)
	f.daemon = newTestDaemon(t, f.r, []surface.Surface{&conversationMovingClaude{Claude: claudesurface.NewClaudeWithRequest(signin.Fixed{Browser: signin.Chrome}, f.claude.Home, f.posts.request), to: reachedRemoteID}})
	f.handler = dashboardRouter(f.daemon)
	return f, hostID
}

func TestDiscoveringLiveProcessOfHostOwnedConversationLeavesTheHostRow(t *testing.T) {
	fixture := claudetest.New(t)
	r, err := registry.Open(registrytest.Path(t))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = r.Close() })
	hostID := pairVpsOwning(t, r, reachedRemoteID)
	fixture.Transcript(reachedRemoteID, fixture.Home)
	fixture.Record(reachedRemoteID, fixture.Home, "session_copied_bridge")
	d := newTestDaemon(t, r, []surface.Surface{claudesurface.NewClaudeWithRequest(signin.Fixed{Browser: signin.Chrome}, fixture.Home, (&orphanPosts{}).request)})
	d.discoverCatalog(context.Background())
	if owner, err := r.SessionHost(reachedRemoteID); err != nil || owner != hostID {
		t.Fatalf("owner=%q err=%v", owner, err)
	}
	if _, found, err := r.RuntimeState(reachedRemoteID); err != nil || found {
		t.Fatalf("runtime state under host-owned id found=%v err=%v", found, err)
	}
	session, err := r.Session(reachedRemoteID)
	if err != nil || session.PID != 0 || session.Transcript != "" || session.Name != "remote" {
		t.Fatalf("host row rewritten by local discovery: %+v err=%v", session, err)
	}
}

func assertNothingRecordedUnder(t *testing.T, f *orphanFixture, hostID string) {
	t.Helper()
	if owner, err := f.r.SessionHost(reachedRemoteID); err != nil || owner != hostID {
		t.Fatalf("owner=%q err=%v", owner, err)
	}
	if _, found, err := f.r.RuntimeState(reachedRemoteID); err != nil || found {
		t.Fatalf("runtime state under host-owned id found=%v err=%v", found, err)
	}
	history, err := f.r.ListHistory(100, "")
	if err != nil {
		t.Fatal(err)
	}
	for _, entry := range history {
		if entry.SessionID == reachedRemoteID {
			t.Fatalf("history under host-owned id: %+v", entry)
		}
	}
}

func TestSendResumingIntoHostOwnedSessionIsUnknownAndRecordsNothingThere(t *testing.T) {
	f, hostID := newReachedHostOwnedFixture(t)
	manager := claudetest.ListenPeerManager(t, f.claude.Home)
	code, body := f.send(t, "owned-1", "hello")
	encoded, _ := json.Marshal(body)
	if code == http.StatusOK || !strings.Contains(string(encoded), "vps") || !strings.Contains(string(encoded), "unknown") {
		t.Fatalf("status=%d body=%s", code, encoded)
	}
	testkit.Eventually(t, "the turn in the host", 10*time.Second, func() bool { return f.host.Containing(t, "hello") >= 1 })
	if f.host.Containing(t, "hello") != 1 || manager.Count("hello") != 0 || f.resumes(t) != 1 {
		t.Fatalf("host turns=%d peer deliveries=%d resumes=%d", f.host.Containing(t, "hello"), manager.Count("hello"), f.resumes(t))
	}
	assertNothingRecordedUnder(t, f, hostID)
}

func TestQueuedSendResumingIntoHostOwnedSessionIsUnknownAndNotRetried(t *testing.T) {
	f, hostID := newReachedHostOwnedFixture(t)
	manager := claudetest.ListenPeerManager(t, f.claude.Home)
	// The turn outlasts the send, so Claude records it after the queue settles the item.
	id, err := f.r.QueueMessageWithKey(f.session.ID, "SLOW 300 queued hello", "owned:queued")
	if err != nil {
		t.Fatal(err)
	}
	for range 3 {
		f.daemon.scanAndRelay(context.Background())
	}
	item, err := f.r.QueueItem(id, nil)
	if err != nil || item.Status != "dead" || !strings.Contains(item.LastError, "vps") {
		t.Fatalf("item=%+v err=%v", item, err)
	}
	testkit.Eventually(t, "the turn in the host", 10*time.Second, func() bool { return f.host.Containing(t, "queued hello") >= 1 })
	if f.host.Containing(t, "queued hello") != 1 || manager.Count("queued hello") != 0 || f.resumes(t) != 1 {
		t.Fatalf("host turns=%d peer deliveries=%d resumes=%d", f.host.Containing(t, "queued hello"), manager.Count("queued hello"), f.resumes(t))
	}
	assertNothingRecordedUnder(t, f, hostID)
}
