package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/daemonapi"
	"github.com/zm2231/agenthail/internal/hosts"
	"github.com/zm2231/agenthail/internal/surface"
)

type appRead struct {
	held     map[string]bool
	needs    int
	families int
}

func TestAnAppNeverLosesAPairedHostsSessionsWhileTheyAreStored(t *testing.T) {
	d, r, _, fake, host := batchedHost(t)
	const sessions, waiting = 6 * hostRowBatch, 30
	rows := make([]dashboardSession, sessions)
	for i := range rows {
		id := fmt.Sprintf("remote-%03d", i)
		rows[i] = dashboardSession{ID: id, Name: id, Surface: surface.KindCodex, RuntimeKind: surface.RuntimeCodexDesktop, Status: surface.StatusIdle, Current: true}
		if i%(sessions/waiting) == 5 {
			rows[i].WaitingOn = &surface.Waiting{Kind: surface.WaitingApproval, ID: "ask-" + id, Since: time.Now()}
			rows[i].Attention = &daemonapi.SessionAttention{Kind: "request"}
		}
	}
	rows[60].Status, rows[60].Subagent = surface.StatusBusy, &surface.Subagent{ParentID: rows[sessions-1].ID, RootID: rows[sessions-1].ID, Depth: 1}
	fake.respond(nil, []string{}, 1)
	fake.snapshot["sessions"] = rows
	node := &federationNode{daemon: d, reg: r, handler: d.dashboardHandler(&dashboardServer{token: dashboardTestToken})}
	recording := recordCatalogStream(t, &moveNode{federationNode: node})
	read := func() (appRead, error) {
		seen := appRead{held: map[string]bool{}}
		var state dashboardState
		var view SessionViewSnapshot
		for target, into := range map[string]any{"/api/v1/snapshot?fresh=1": &state, "/api/v1/snapshot?scope=current&limit=1": &view} {
			response := node.request(t, http.MethodGet, target, nil)
			if response.Code != http.StatusOK {
				return seen, fmt.Errorf("%s answered %d: %s", target, response.Code, response.Body)
			}
			if err := json.Unmarshal(response.Body.Bytes(), into); err != nil {
				return seen, err
			}
		}
		for _, row := range state.Sessions {
			if _, id, remote := hosts.Split(row.ID); remote {
				seen.held[id] = row.UnavailableReason == ""
				if row.Attention != nil {
					seen.needs++
				}
			}
		}
		seen.families = view.View.Summary.AttentionFamilies
		return seen, nil
	}
	connect := func() {
		if _, err := d.reconcileHost(context.Background(), host); err != nil {
			t.Error(err)
		}
	}
	for _, phase := range []struct {
		what    string
		change  func()
		upserts int
		up      bool
	}{
		{"first pairing", connect, 1, true},
		{"reconnect with nothing changed", connect, 0, true},
		{"going down", func() { d.markHostDown(context.Background(), host, errors.New("synthetic outage")) }, 1, false},
		{"reconnect after being down", connect, 1, true},
	} {
		before, err := read()
		if err != nil {
			t.Fatal(err)
		}
		recording.caughtUp(t)
		recording.mu.Lock()
		sent := len(recording.events)
		recording.mu.Unlock()
		finished := make(chan struct{})
		go func() { defer close(finished); phase.change() }()
		between := 0
		check := func(last appRead) appRead {
			now, err := read()
			if err != nil {
				t.Fatal(err)
			}
			for id, up := range last.held {
				is, listed := now.held[id]
				if !listed {
					t.Errorf("%s: a snapshot lost %s", phase.what, id)
				} else if is != up && is != phase.up {
					t.Errorf("%s: %s went back to available=%v", phase.what, id, is)
				}
			}
			if now.needs < last.needs || now.families < last.families {
				t.Errorf("%s: Needs you fell from %d rows and %d families to %d and %d", phase.what, last.needs, last.families, now.needs, now.families)
			}
			settled := 0
			for _, up := range now.held {
				if up == phase.up {
					settled++
				}
			}
			if settled > 0 && settled < sessions {
				between++
			}
			return now
		}
		last := before
		for running := true; running; {
			select {
			case <-finished:
				running = false
			default:
				last = check(last)
			}
		}
		last = check(last)
		if len(last.held) != sessions || last.needs != waiting || last.families != waiting {
			t.Errorf("%s: ended with %d sessions, %d waiting rows and %d waiting families", phase.what, len(last.held), last.needs, last.families)
		}
		recording.caughtUp(t)
		recording.mu.Lock()
		events := recording.events[sent:]
		recording.mu.Unlock()
		upserts, needs := map[string]int{}, 0
		for _, event := range events {
			switch event.Type {
			case "session.removed":
				t.Errorf("%s: the stream sent %s", phase.what, event.Data)
			case "session.upserted":
				var data struct {
					Session dashboardSession `json:"session"`
				}
				if err := json.Unmarshal(event.Data, &data); err != nil {
					t.Fatal(err)
				}
				upserts[data.Session.ID]++
				if (data.Session.UnavailableReason == "") != phase.up {
					t.Errorf("%s: the stream sent %s with unavailable=%q", phase.what, data.Session.ID, data.Session.UnavailableReason)
				}
				if data.Session.Attention != nil {
					needs++
				}
			}
		}
		for _, row := range rows {
			if count := upserts[hosts.Qualify(host.record.ID, row.ID)]; count != phase.upserts {
				t.Errorf("%s: the stream sent %s %d times, want %d", phase.what, row.ID, count, phase.upserts)
			}
		}
		if needs != waiting*phase.upserts {
			t.Errorf("%s: the stream sent %d waiting rows", phase.what, needs)
		}
		if phase.upserts > 0 && between == 0 {
			t.Errorf("%s: no snapshot was read between two batches", phase.what)
		}
	}
}
