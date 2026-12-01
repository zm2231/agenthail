package daemon

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"testing"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/registry/registrytest"
	"github.com/zm2231/agenthail/internal/surface"
)

type turnSteerSurface struct {
	*daemonSurface
	turnID string
}

func (f *turnSteerSurface) SteerWithImages(ctx context.Context, session *surface.Session, message string, _ surface.Uploads) (string, error) {
	return f.turnID, f.Steer(ctx, session, message)
}

type pastSend struct {
	Kind         string `json:"kind"`
	Message      string `json:"message"`
	Operation    string `json:"operation"`
	Evidence     string `json:"evidence"`
	CompletionID string `json:"completionId"`
}

func sessionHistory(t *testing.T, d *Daemon, sessionID string) []pastSend {
	t.Helper()
	rec := httptest.NewRecorder()
	d.dashboardHistoryHandler(rec, httptest.NewRequest(http.MethodGet, "/api/v1/history?sessionId="+sessionID, nil))
	if rec.Code != http.StatusOK {
		t.Fatalf("history status=%d body=%s", rec.Code, rec.Body)
	}
	var page struct {
		Items []pastSend `json:"items"`
	}
	if err := json.Unmarshal(rec.Body.Bytes(), &page); err != nil {
		t.Fatal(err)
	}
	return page.Items
}

func historyKind(t *testing.T, items []pastSend, kind string) pastSend {
	t.Helper()
	for _, item := range items {
		if item.Kind == kind {
			return item
		}
	}
	t.Fatalf("no %s entry in %+v", kind, items)
	return pastSend{}
}

func TestPastSteerKeepsItsTextAndShowsTheTurnThatAnsweredIt(t *testing.T) {
	d, r, base, from, to := daemonFixture(t)
	to.Status = surface.StatusBusy
	if err := r.RecordObservedSession(to); err != nil {
		t.Fatal(err)
	}
	adapter := &turnSteerSurface{daemonSurface: base, turnID: "turn-running"}
	d.Surfaces = []surface.Surface{adapter}
	base.observations[to.ID] = &surface.TurnObservation{Status: surface.StatusBusy, ActiveTurnID: "turn-running", CompletedTurnID: "turn-before", Reply: &surface.ReplyResult{Done: true}}
	d.observeSession(t.Context(), adapter, &to)
	ctx := surface.WithSourceSessionID(t.Context(), from.ID)
	if _, err := d.dispatcher().Steer(ctx, adapter, &to, "run the race tests too", ""); err != nil {
		t.Fatal(err)
	}
	steer := historyKind(t, sessionHistory(t, d, to.ID), "control-accepted")
	if steer.Message != "run the race tests too" || steer.Operation != "steer" || steer.Evidence != "delivered" || steer.CompletionID != "" {
		t.Fatalf("steer before its turn ended = %+v", steer)
	}
	base.observations[to.ID] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "turn-running", Reply: &surface.ReplyResult{Done: true, Text: "ran them"}}
	d.observeSession(t.Context(), adapter, &to)
	steer = historyKind(t, sessionHistory(t, d, to.ID), "control-accepted")
	if steer.CompletionID != "turn-running" || steer.Evidence != "reply_observed" || steer.Message != "run the race tests too" {
		t.Fatalf("answered steer = %+v", steer)
	}
}

func TestPastQueuedSendShowsItsAnswerOnlyWhenTheTurnReplied(t *testing.T) {
	for _, tc := range []struct {
		name       string
		reply      surface.ReplyResult
		completion string
		evidence   surface.DeliveryEvidence
	}{
		{name: "answered", reply: surface.ReplyResult{Done: true, Text: "done"}, completion: "turn-queued", evidence: surface.EvidenceReplyObserved},
		{name: "failed turn", reply: surface.ReplyResult{Done: true, Error: "model error"}, evidence: surface.EvidenceDelivered},
	} {
		t.Run(tc.name, func(t *testing.T) {
			d, r, fake, from, to := daemonFixture(t)
			if _, _, err := r.QueueDeliveryWithIntent(to.ID, "deliver later", "", surface.SendOptions{SourceSessionID: from.ID}); err != nil {
				t.Fatal(err)
			}
			fake.turnID = "turn-queued"
			fake.observations[to.ID] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "turn-before", Reply: &surface.ReplyResult{Done: true}}
			d.observeSession(t.Context(), fake, &to)
			d.drainMessageQueue(t.Context(), fake, &to)
			sent := historyKind(t, sessionHistory(t, d, to.ID), "delivered")
			if sent.Message != "deliver later" || sent.Evidence != "delivered" || sent.CompletionID != "" {
				t.Fatalf("send before its turn ended = %+v", sent)
			}
			reply := tc.reply
			fake.observations[to.ID] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "turn-queued", Reply: &reply}
			d.observeSession(t.Context(), fake, &to)
			sent = historyKind(t, sessionHistory(t, d, to.ID), "delivered")
			if sent.CompletionID != tc.completion || sent.Evidence != string(tc.evidence) {
				t.Fatalf("send after its turn ended = %+v", sent)
			}
		})
	}
}

func TestSendAnsweredAfterADaemonRestartStillGetsItsCompletion(t *testing.T) {
	path := registrytest.Path(t)
	r, err := registry.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	from := surface.Session{ID: "from", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusIdle}
	to := surface.Session{ID: "to", Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusIdle}
	for _, session := range []surface.Session{from, to} {
		if err := r.RecordObservedSession(session); err != nil {
			t.Fatal(err)
		}
	}
	fake := &daemonSurface{sessions: map[string]surface.Session{"from": from, "to": to}, observations: map[string]*surface.TurnObservation{}, accepted: true, turnID: "turn-queued"}
	if _, _, err := r.QueueDeliveryWithIntent(to.ID, "deliver before the restart", "", surface.SendOptions{SourceSessionID: from.ID}); err != nil {
		t.Fatal(err)
	}
	before := newTestDaemon(t, r, []surface.Surface{fake})
	fake.observations[to.ID] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "turn-before", Reply: &surface.ReplyResult{Done: true}}
	before.observeSession(t.Context(), fake, &to)
	before.drainMessageQueue(t.Context(), fake, &to)
	before.sources.shutdown()
	before.background.stop()
	if err := r.Close(); err != nil {
		t.Fatal(err)
	}

	reopened, err := registry.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { reopened.Close() })
	after := newTestDaemon(t, reopened, []surface.Surface{fake})
	fake.observations[to.ID] = &surface.TurnObservation{Status: surface.StatusIdle, CompletedTurnID: "turn-queued", Reply: &surface.ReplyResult{Done: true, Text: "done"}}
	after.observeSession(t.Context(), fake, &to)
	sent := historyKind(t, sessionHistory(t, after, to.ID), "delivered")
	if sent.Message != "deliver before the restart" || sent.CompletionID != "turn-queued" || sent.Evidence != "reply_observed" {
		t.Fatalf("send answered after a restart = %+v", sent)
	}
}
