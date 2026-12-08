package daemon

import (
	"fmt"
	"strings"
	"testing"
)

func TestALedgerWriteWithAMisplacedKeyIsRefusedAndNamesWhereTheKeyGoes(t *testing.T) {
	d, _, _, _, _, _ := questionDaemon(t)
	server := mcpServer(t, d)
	worker, _ := d.Registry.Session("s1")
	session := mcpSession(t, server, issueMCPToken(t, d, *worker))
	write := func(id string, request map[string]any) (map[string]any, bool) {
		return callMCP(t, session, "agenthail_ledger_write", map[string]any{"op": "work", "clientRequestId": id, "request": request})
	}
	refusals := []struct {
		request map[string]any
		names   []string
	}{
		{map[string]any{"action": "add", "text": "fix the flag", "type": "bug", "priority": "P1"}, []string{`"type" as fields.type`, `"priority" as fields.priority`}},
		{map[string]any{"action": "add", "text": "fix the flag", "fields": map[string]any{"type": "bug", "prio": "P1"}}, []string{`"prio"`}},
		{map[string]any{"action": "edit", "itemId": "widget-W1", "priority": "P0"}, []string{`"priority" as change.priority`}},
	}
	for i, refusal := range refusals {
		out, refused := write(fmt.Sprintf("bad-%d", i), refusal.request)
		message := fmt.Sprint(out["message"])
		for _, name := range refusal.names {
			if !refused || !strings.Contains(message, name) {
				t.Fatalf("request %v: refused=%v out=%v, want a refusal naming %s", refusal.request, refused, out, name)
			}
		}
	}
	out, refused := write("good", map[string]any{"action": "add", "text": "fix the flag", "fields": map[string]any{"type": "bug", "priority": "P1"}})
	item, _ := out["item"].(map[string]any)
	if refused || item["id"] != "widget-W1" || item["type"] != "bug" || item["priority"] != "P1" {
		t.Fatalf("a well-formed add = %v, want widget-W1 as a P1 bug with nothing recorded before it", out)
	}
}

func TestAnItemWhoseTimelineOutgrowsTheMCPLimitStillTakesWritesAndReads(t *testing.T) {
	d, _, _, _, _, _ := questionDaemon(t)
	server := mcpServer(t, d)
	worker, _ := d.Registry.Session("s1")
	session := mcpSession(t, server, issueMCPToken(t, d, *worker))
	write := func(id string, request map[string]any) map[string]any {
		t.Helper()
		out, refused := callMCP(t, session, "agenthail_ledger_write", map[string]any{"op": "work", "clientRequestId": id, "request": request})
		if refused {
			t.Fatalf("%s refused: %v", id, out)
		}
		return out
	}
	write("add", map[string]any{"action": "add", "text": "long running work", "fields": map[string]any{"type": "task", "priority": "P2"}})
	write("add after", map[string]any{"action": "add", "text": "next work", "fields": map[string]any{"type": "task", "priority": "P2"}})
	write("claim", map[string]any{"action": "claim", "itemId": "widget-W1"})
	entry := strings.Repeat("progress ", 100)
	logs := 2 * mcpOutputLimit / len(entry)
	for i := range logs {
		out := write(fmt.Sprintf("log-%d", i), map[string]any{"action": "log", "itemId": "widget-W1", "logType": "progress", "text": fmt.Sprintf("%d %s", i, entry)})
		item, _ := out["item"].(map[string]any)
		if !strings.Contains(fmt.Sprint(out["readback"]), "widget-W1") || item["id"] != "widget-W1" {
			t.Fatalf("log %d reply %v does not say what was recorded", i, out)
		}
	}
	out, refused := callMCP(t, session, "agenthail_ledger_read", map[string]any{"view": "item", "id": "widget-W1"})
	if refused {
		t.Fatalf("item read refused: %v", out)
	}
	item, _ := out["item"].(map[string]any)
	newestKept := func(item map[string]any) {
		t.Helper()
		if omitted, _ := item["timelineOmitted"].(float64); omitted <= 0 {
			t.Fatalf("item = %v, want older entries omitted", item)
		}
		timeline, _ := item["timeline"].([]any)
		newest, _ := timeline[len(timeline)-1].(map[string]any)
		if !strings.HasPrefix(fmt.Sprint(newest["text"]), fmt.Sprintf("%d ", logs-1)) {
			t.Fatalf("newest timeline entry = %v, want log %d", newest, logs-1)
		}
	}
	newestKept(item["item"].(map[string]any))

	for _, limit := range []int{1, 100} {
		var paged []map[string]any
		cursor := ""
		for range 5 {
			args := map[string]any{"view": "work", "limit": limit}
			if cursor != "" {
				args["cursor"] = cursor
			}
			out, refused := callMCP(t, session, "agenthail_ledger_read", args)
			if refused {
				t.Fatalf("work page at limit %d after %q refused: %v", limit, cursor, out)
			}
			for _, entry := range out["work"].([]any) {
				paged = append(paged, entry.(map[string]any))
			}
			if cursor, _ = out["nextCursor"].(string); cursor == "" {
				break
			}
		}
		if len(paged) != 2 || paged[0]["id"] != "widget-W1" || paged[1]["id"] != "widget-W2" {
			t.Fatalf("work pages at limit %d = %v, want widget-W1 then widget-W2", limit, paged)
		}
		newestKept(paged[0])
	}
}

func TestABatchWriteWhoseReplyIsTooLargeStillReportsItWasMade(t *testing.T) {
	d, _, _, _, _, _ := questionDaemon(t)
	server := mcpServer(t, d)
	worker, _ := d.Registry.Session("s1")
	session := mcpSession(t, server, issueMCPToken(t, d, *worker))
	write := func(id string, request map[string]any) (map[string]any, bool) {
		return callMCP(t, session, "agenthail_ledger_write", map[string]any{"op": "work", "clientRequestId": id, "request": request})
	}
	description := strings.Repeat("context ", 900)
	var ids []any
	for i := range 3 {
		out, refused := write(fmt.Sprintf("add-%d", i), map[string]any{"action": "add", "text": fmt.Sprintf("part %d", i), "fields": map[string]any{"type": "task", "description": description}})
		item, _ := out["item"].(map[string]any)
		if refused || item["id"] == nil {
			t.Fatalf("add %d = %v", i, out)
		}
		ids = append(ids, item["id"])
	}
	out, refused := write("feature", map[string]any{"action": "add", "text": "the whole thing", "fields": map[string]any{"type": "feature"}})
	feature, _ := out["item"].(map[string]any)
	if refused || feature["id"] == nil {
		t.Fatalf("feature add = %v", out)
	}
	move := map[string]any{"action": "edit", "itemIds": ids, "change": map[string]any{"parent": feature["id"]}}
	for _, attempt := range []string{"first", "retry"} {
		out, refused := write("move", move)
		if refused || out["done"] != true || !strings.Contains(fmt.Sprint(out["readback"]), fmt.Sprint(ids[2])) {
			t.Fatalf("%s move = %v refused=%v, want it reported as made", attempt, out, refused)
		}
	}
	read, refused := callMCP(t, session, "agenthail_ledger_read", map[string]any{"view": "item", "id": ids[2]})
	found, _ := read["item"].(map[string]any)
	parent, _ := found["parent"].(map[string]any)
	if refused || parent["id"] != feature["id"] {
		t.Fatalf("item after the move = %v, want it under %v", read, feature["id"])
	}
}
