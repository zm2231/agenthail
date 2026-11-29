package daemon

import (
	"encoding/json"
	"fmt"
	"net/http"
	"strings"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func relayControl(t *testing.T, handler http.Handler, body string) (int, map[string]any) {
	t.Helper()
	response := serveDashboardRequest(handler, http.MethodPost, "/api/action", body)
	var decoded map[string]any
	_ = json.Unmarshal(response.Body.Bytes(), &decoded)
	return response.Code, decoded
}

func onlyRoute(t *testing.T, r *registry.Registry) registry.RouteRow {
	t.Helper()
	routes, err := r.ListRoutes()
	if err != nil || len(routes) != 1 {
		t.Fatalf("routes=%+v err=%v", routes, err)
	}
	return routes[0]
}

func queuedText(t *testing.T, d *Daemon, sessionID string) []string {
	t.Helper()
	rows, err := d.Registry.ActiveQueue(sessionID, d.adapters())
	if err != nil {
		t.Fatal(err)
	}
	var texts []string
	for _, row := range rows {
		texts = append(texts, row.Message)
	}
	return texts
}

func TestAPausedRelaySkipsWhatItsSourceSaidAndResumesFromThere(t *testing.T) {
	d, r, _, from, to := daemonFixture(t)
	handler := dashboardRouter(d)
	id, err := r.AddRoute(from.ID, to.ID, ".*")
	if err != nil {
		t.Fatal(err)
	}
	d.fireRelays(&from, "turn-1", 0, "before the pause")
	if code, body := relayControl(t, handler, fmt.Sprintf(`{"action":"relay-pause","relayId":%d}`, id)); code != http.StatusOK {
		t.Fatalf("pause code=%d body=%v", code, body)
	}
	d.fireRelays(&from, "turn-2", 0, "said while paused")
	d.fireRelays(&from, "turn-3", 0, "also said while paused")
	if route := onlyRoute(t, r); !route.Paused || route.PausedAt == "" || route.PendingCount != 2 || route.FireCount != 1 || route.LastError != "" {
		t.Fatalf("paused route=%+v", route)
	}
	code, body := relayControl(t, handler, fmt.Sprintf(`{"action":"relay-resume","relayId":%d}`, id))
	if code != http.StatusOK || body["skipped"] != float64(2) {
		t.Fatalf("resume code=%d body=%v, want 2 skipped", code, body)
	}
	d.fireRelays(&from, "turn-4", 0, "after the resume")
	texts := queuedText(t, d, to.ID)
	if len(texts) != 2 || !strings.HasSuffix(texts[0], "before the pause") || !strings.HasSuffix(texts[1], "after the resume") {
		t.Fatalf("queued=%q, want only the replies from outside the pause", texts)
	}
	if route := onlyRoute(t, r); route.Paused || route.PendingCount != 0 || route.FireCount != 2 {
		t.Fatalf("resumed route=%+v", route)
	}
	if code, body := relayControl(t, handler, fmt.Sprintf(`{"action":"relay-resume","relayId":%d}`, id)); code != http.StatusOK || body["skipped"] != float64(0) {
		t.Fatalf("resuming a running relay code=%d body=%v", code, body)
	}
}

func TestEditingARelayKeepsItsHistoryAndJudgesNewRepliesByTheNewSettings(t *testing.T) {
	d, r, _, from, to := daemonFixture(t)
	handler := dashboardRouter(d)
	id, err := r.AddRoute(from.ID, to.ID, ".*")
	if err != nil {
		t.Fatal(err)
	}
	d.fireRelays(&from, "turn-1", 0, "first reply")
	if code, body := relayControl(t, handler, fmt.Sprintf(`{"action":"relay-edit","relayId":%d,"pattern":"^SHIP","once":true}`, id)); code != http.StatusOK {
		t.Fatalf("edit code=%d body=%v", code, body)
	}
	d.fireRelays(&from, "turn-2", 0, "not yet")
	d.fireRelays(&from, "turn-3", 0, "SHIP it")
	texts := queuedText(t, d, to.ID)
	if len(texts) != 2 || !strings.HasSuffix(texts[1], "SHIP it") {
		t.Fatalf("queued=%q", texts)
	}
	route := onlyRoute(t, r)
	if route.ID != id || route.FireCount != 2 || route.Pattern != "^SHIP" || !route.Once || route.Active {
		t.Fatalf("edited route=%+v, want the same relay completed by its one matching reply", route)
	}
	for _, action := range []string{`"relay-pause"`, `"relay-edit","pattern":"x"`} {
		if code, _ := relayControl(t, handler, fmt.Sprintf(`{"action":%s,"relayId":%d}`, action, id)); code == http.StatusOK {
			t.Fatalf("%s on a complete relay succeeded", action)
		}
	}
}

func TestEditingARelayRefusesABadPatternOrACycle(t *testing.T) {
	d, r, _, from, to := daemonFixture(t)
	handler := dashboardRouter(d)
	forward, err := r.AddRoute(from.ID, to.ID, ".*")
	if err != nil {
		t.Fatal(err)
	}
	third := to
	third.ID = "third"
	if err := r.RecordObservedSession(third); err != nil {
		t.Fatal(err)
	}
	back, err := r.AddRoute(to.ID, third.ID, ".*")
	if err != nil {
		t.Fatal(err)
	}
	for _, body := range []string{
		fmt.Sprintf(`{"action":"relay-edit","relayId":%d,"pattern":"("}`, forward),
		fmt.Sprintf(`{"action":"relay-edit","relayId":%d,"toId":%q}`, back, from.ID),
		fmt.Sprintf(`{"action":"relay-edit","relayId":%d}`, forward),
	} {
		if code, _ := relayControl(t, handler, body); code != http.StatusBadRequest {
			t.Fatalf("%s: code=%d, want 400", body, code)
		}
	}
	routes, err := r.ListRoutes()
	if err != nil || routes[0].Pattern != ".*" || routes[1].ToSession != third.ID {
		t.Fatalf("routes=%+v err=%v, want both unchanged", routes, err)
	}
}

func TestAGoalThatCompletedWhileItsRelayWasPausedIsNotRelayedAfterResuming(t *testing.T) {
	d, r, fake, from, to := goalRelayFixture(t, false)
	handler := dashboardRouter(d)
	id := onlyRoute(t, r).ID
	if code, body := relayControl(t, handler, fmt.Sprintf(`{"action":"relay-pause","relayId":%d}`, id)); code != http.StatusOK {
		t.Fatalf("pause code=%d body=%v", code, body)
	}
	fake.changeGoal(func(g *surface.GoalState) { g.Status, g.UpdatedAt = surface.GoalStatusComplete, time.Now() })
	finishTurn(d, fake, &from, "done-while-paused")
	if code, body := relayControl(t, handler, fmt.Sprintf(`{"action":"relay-resume","relayId":%d}`, id)); code != http.StatusOK || body["skipped"] != float64(1) {
		t.Fatalf("resume code=%d body=%v", code, body)
	}
	finishTurn(d, fake, &from, "a later turn")
	if queued := queuedTo(t, r, to.ID); len(queued) != 0 {
		t.Fatalf("queued=%+v, want the goal that ended during the pause left unrelayed", queued)
	}
	fake.changeGoal(func(g *surface.GoalState) {
		g.Objective, g.Status, g.CreatedAt, g.UpdatedAt = "next", surface.GoalStatusActive, time.Now(), time.Now()
	})
	finishTurn(d, fake, &from, "working on the next goal")
	fake.changeGoal(func(g *surface.GoalState) { g.Status, g.UpdatedAt = surface.GoalStatusComplete, time.Now() })
	finishTurn(d, fake, &from, "next goal done")
	if queued := queuedTo(t, r, to.ID); len(queued) != 1 || !strings.HasSuffix(queued[0].Message, "next goal done") {
		t.Fatalf("queued=%+v, want the next goal's result", queued)
	}
}

func TestAGoalStillRunningWhenItsRelayResumesIsRelayedWhenItCompletes(t *testing.T) {
	d, r, fake, from, to := goalRelayFixture(t, false)
	handler := dashboardRouter(d)
	id := onlyRoute(t, r).ID
	relayControl(t, handler, fmt.Sprintf(`{"action":"relay-pause","relayId":%d}`, id))
	finishTurn(d, fake, &from, "working while paused")
	if code, body := relayControl(t, handler, fmt.Sprintf(`{"action":"relay-resume","relayId":%d}`, id)); code != http.StatusOK {
		t.Fatalf("resume code=%d body=%v", code, body)
	}
	fake.changeGoal(func(g *surface.GoalState) { g.Status, g.UpdatedAt = surface.GoalStatusComplete, time.Now() })
	finishTurn(d, fake, &from, "done")
	if queued := queuedTo(t, r, to.ID); len(queued) != 1 || !strings.HasSuffix(queued[0].Message, "done") {
		t.Fatalf("queued=%+v, want the goal's result once it completes", queued)
	}
}
