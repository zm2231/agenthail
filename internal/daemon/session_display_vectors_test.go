package daemon

import (
	"encoding/json"
	"maps"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/zm2231/agenthail/internal/daemonapi"
)

func TestSessionDisplayKindsMatchTheSharedVectors(t *testing.T) {
	raw, err := os.ReadFile(filepath.Join("..", "..", "scripts", "fixtures", "session-display-vectors.json"))
	if err != nil {
		t.Fatal(err)
	}
	var vectors struct {
		Now   time.Time      `json:"now"`
		Base  map[string]any `json:"base"`
		Cases []struct {
			Name  string         `json:"name"`
			Patch map[string]any `json:"patch"`
			Kind  string         `json:"kind"`
			Need  *struct {
				HeldBy    string `json:"heldBy"`
				Attention string `json:"attention"`
				SetAside  string `json:"setAside"`
			} `json:"need"`
			Shown *struct {
				Kind  string `json:"kind"`
				Label string `json:"label"`
			} `json:"shown"`
		} `json:"cases"`
	}
	if err := json.Unmarshal(raw, &vectors); err != nil {
		t.Fatal(err)
	}
	kinds := map[string]bool{}
	for _, vector := range vectors.Cases {
		fields := maps.Clone(vectors.Base)
		maps.Copy(fields, vector.Patch)
		encoded, _ := json.Marshal(fields)
		var row dashboardSession
		if err := json.Unmarshal(encoded, &row); err != nil {
			t.Fatalf("%s: %v", vector.Name, err)
		}
		if got := sessionDisplay(row, vectors.Now).Kind; got != vector.Kind {
			t.Errorf("%s: daemon says %q, vectors say %q", vector.Name, got, vector.Kind)
		}
		kinds[vector.Kind] = true
		if vector.Need != nil && vector.Shown == nil {
			t.Fatalf("%s: a need must say what the row shows", vector.Name)
		}
		if vector.Shown == nil {
			continue
		}
		display := sessionDisplay(row, vectors.Now)
		row.Display = &display
		if vector.Need != nil {
			need := rowNeed{heldBy: vector.Need.HeldBy}
			if need.heldBy != "" {
				need.held = &leadHandledItem{SessionID: row.ID, HeldBy: "lead"}
			}
			if vector.Need.Attention != "" {
				need.attention = &daemonapi.SessionAttention{Kind: vector.Need.Attention}
			}
			if vector.Need.SetAside != "" {
				need.setAside = &decisionItem{SessionID: row.ID, Kind: vector.Need.SetAside}
			}
			need.apply(&row)
		}
		if row.Display.Kind != vector.Shown.Kind || row.Display.Label != vector.Shown.Label {
			t.Errorf("%s: the row shows %s %q, vectors say %s %q", vector.Name, row.Display.Kind, row.Display.Label, vector.Shown.Kind, vector.Shown.Label)
		}
	}
	for _, kind := range []string{"unavailable", "waiting", "working", "limited", "finishing", "queued", "offline", "idle"} {
		if !kinds[kind] {
			t.Errorf("no vector shows the %q kind", kind)
		}
	}
}
