package daemon

import (
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/testkit"
)

type overviewBase struct {
	Daemon struct {
		Stale bool `json:"stale"`
		PID   int  `json:"pid"`
	} `json:"daemon"`
	Projects []json.RawMessage `json:"projects"`
}

func readOverview(t *testing.T, response *httptest.ResponseRecorder) overviewBase {
	t.Helper()
	var base overviewBase
	if response.Code != http.StatusOK || json.Unmarshal(response.Body.Bytes(), &base) != nil {
		t.Fatalf("overview status=%d body=%s", response.Code, response.Body)
	}
	return base
}

func TestAfterARestartTheOverviewAnswersFromTheSavedOneBeforeItsFirstBuild(t *testing.T) {
	d, _, _, before, handler, _ := baseFixture(t)
	built := readOverview(t, getSnapshot(t, handler, "/api/v1/snapshot?sessions=none", ""))
	d.saveOverview(before)
	if info, err := os.Stat(overviewPath()); err != nil || info.Mode().Perm() != 0o600 {
		t.Fatalf("saved overview: %v, %v; want a file only its user reads", info, err)
	}

	after := &dashboardServer{token: "secret"}
	d.restoreOverview(after)
	restarted := d.dashboardHandler(after)
	d.catalogView.mu.Lock()
	answered := make(chan *httptest.ResponseRecorder, 1)
	go func() { answered <- getSnapshot(t, restarted, "/api/v1/snapshot?sessions=none", "") }()
	select {
	case response := <-answered:
		d.catalogView.mu.Unlock()
		saved := readOverview(t, response)
		if !saved.Daemon.Stale || saved.Daemon.PID != os.Getpid() || len(saved.Projects) != len(built.Projects) || len(saved.Projects) == 0 {
			t.Fatalf("overview after the restart: stale=%v pid=%d projects=%d; want the saved %d projects marked stale under this daemon", saved.Daemon.Stale, saved.Daemon.PID, len(saved.Projects), len(built.Projects))
		}
	case <-time.After(10 * time.Second):
		d.catalogView.mu.Unlock()
		<-answered
		t.Fatal("the overview after the restart waited for its first build instead of answering from the saved one")
	}
	testkit.Eventually(t, "the overview current once its first build lands", 10*time.Second, func() bool {
		return !readOverview(t, getSnapshot(t, restarted, "/api/v1/snapshot?sessions=none", "")).Daemon.Stale
	})
}

func TestASavedOverviewThatDoesNotFitThisDaemonIsIgnored(t *testing.T) {
	rewrite := func(field, value string) func(t *testing.T) {
		return func(t *testing.T) {
			var saved map[string]json.RawMessage
			data, err := os.ReadFile(overviewPath())
			if err == nil {
				err = json.Unmarshal(data, &saved)
			}
			if err != nil {
				t.Fatal(err)
			}
			saved[field] = json.RawMessage(value)
			data, _ = json.Marshal(saved)
			if err := os.WriteFile(overviewPath(), data, 0o600); err != nil {
				t.Fatal(err)
			}
		}
	}
	for name, spoil := range map[string]func(t *testing.T){
		"unreadable": func(t *testing.T) {
			if err := os.WriteFile(overviewPath(), []byte("{not json"), 0o600); err != nil {
				t.Fatal(err)
			}
		},
		"another build": rewrite("build", `{"version":"v0.0.1","revision":"elsewhere"}`),
		"another host":  rewrite("hostId", `"h-elsewhere"`),
	} {
		t.Run(name, func(t *testing.T) {
			d, _, _, before, handler, _ := baseFixture(t)
			getSnapshot(t, handler, "/api/v1/snapshot?sessions=none", "")
			testkit.Eventually(t, "the overview saved after its build", 10*time.Second, func() bool {
				before.saveMu.Lock()
				defer before.saveMu.Unlock()
				return !before.saving
			})
			d.saveOverview(before)
			spoil(t)
			after := &dashboardServer{token: "secret"}
			d.restoreOverview(after)
			if base := readOverview(t, getSnapshot(t, d.dashboardHandler(after), "/api/v1/snapshot?sessions=none", "")); base.Daemon.Stale {
				t.Fatal("the first overview came from a saved one that does not fit this daemon; want it built")
			}
		})
	}
}
