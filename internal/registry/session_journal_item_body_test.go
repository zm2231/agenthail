package registry

import (
	"encoding/json"
	"strings"
	"testing"

	"github.com/zm2231/agenthail/internal/surface"
)

func TestAToolResultReadWhileItIsRewrittenNeverMixesBodies(t *testing.T) {
	r := openTestRegistry(t)
	session := surface.Session{ID: "rewrites", Surface: surface.KindClaude, RuntimeKind: surface.RuntimeClaudeCLI}
	if err := r.RecordObservedSession(session); err != nil {
		t.Fatal(err)
	}
	bodies := map[string]string{"a": strings.Repeat("a", 900), "b": strings.Repeat("b", 5000)}
	write := func(name string) error {
		row := map[string]string{"op": "upsert", "body": bodies[name]}
		entry := SessionJournalEntry{SessionID: session.ID, Kind: "toolResult", ProviderKey: "timeline:tool"}
		if name == "b" {
			row["body"] = "b"
			entry.BodyRef, entry.FullBody = "ref-b", []byte(bodies[name])
		}
		entry.Payload, _ = json.Marshal(row)
		_, _, err := r.AppendSessionJournalEntry(entry, SessionJournalRetention{Count: 10, Bytes: 1 << 20})
		return err
	}
	if err := write("a"); err != nil {
		t.Fatal(err)
	}
	stop, stopped := make(chan struct{}), make(chan error, 1)
	go func() {
		for names := []string{"b", "a"}; ; names[0], names[1] = names[1], names[0] {
			select {
			case <-stop:
				stopped <- nil
				return
			default:
			}
			if err := write(names[0]); err != nil {
				stopped <- err
				return
			}
		}
	}()
	seen := map[string]int{}
	for reads := 0; reads < 2000; reads++ {
		part, err := r.SessionJournalToolResultRange(session.ID, "timeline:tool", 0, 1<<16, nil)
		if err != nil {
			t.Errorf("read %d: %v", reads, err)
			break
		}
		name := string(part.Body[:1])
		seen[name]++
		if string(part.Body) != bodies[name] || part.Total != len(bodies[name]) {
			t.Errorf("read %d mixed two bodies: %d bytes, total %d", reads, len(part.Body), part.Total)
			break
		}
	}
	close(stop)
	if err := <-stopped; err != nil {
		t.Fatal(err)
	}
	if seen["a"] == 0 || seen["b"] == 0 {
		t.Fatalf("the reads never crossed a rewrite: %v", seen)
	}
}
