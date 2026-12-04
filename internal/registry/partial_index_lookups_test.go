package registry

import (
	"path/filepath"
	"slices"
	"strings"
	"testing"
)

func TestLookupsOnPartiallyIndexedColumnsReadTheirIndex(t *testing.T) {
	r, err := Open(filepath.Join(t.TempDir(), "registry.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer r.Close()
	from, where, pageArgs := catalogPageSQL(CatalogPageRequest{ParentID: "parent", Scope: "all"}, CatalogListing{})
	for _, read := range []struct {
		name, query, table, index string
		args                      []any
	}{
		{"pending by delivery key", `SELECT id FROM message_queue WHERE ` + pendingByDeliveryKey, "message_queue", "message_queue_delivery_key", []any{"k"}},
		{"child sessions", childSessionsQuery, "sessions", "sessions_parent", []any{"parent"}},
		{"child sessions page", `SELECT s.id ` + from + ` WHERE ` + where, "s", "sessions_parent", pageArgs},
		{"inbox message", inboxSelect + inboxByUUID, "m", "agent_inbox_message", []any{"i", "u"}},
		{"idle compaction", `SELECT 1 FROM idle_compactions WHERE ` + byQueue, "idle_compactions", "idle_compactions_queue", []any{1}},
		{"work for session", workRecordsSQL(`WHERE ` + workBySession), "work_records", "work_records_session", []any{"s"}},
		{"work records rekey", workRecordsRekey, "work_records", "work_records_session", []any{"old", "new"}},
		{"intent by queue", `SELECT id FROM delivery_intents WHERE ` + byQueue, "delivery_intents", "delivery_intents_queue", []any{1}},
		{"queued delivery problems", queueProblemsQuery, "di", "delivery_intents_queue", []any{1, 1}},
		{"intents of queued messages", `UPDATE delivery_intents SET target_session_id='' WHERE queue_id IN (SELECT id FROM message_queue WHERE session_id=?)` + queuedIntents, "delivery_intents", "delivery_intents_queue", []any{"s"}},
	} {
		if !readsIndex(queryPlan(t, r, read.query, read.args...), read.table, read.index) {
			t.Errorf("%s does not read %s through %s:\n%s", read.name, read.table, read.index, strings.Join(queryPlan(t, r, read.query, read.args...), "\n"))
		}
	}
	if plan := queryPlan(t, r, intentProblemsQuery); !slices.Contains(plan, "SCAN delivery_intents USING INDEX delivery_intents_sent_failure") {
		t.Errorf("failed sent intents are not read through delivery_intents_sent_failure:\n%s", strings.Join(plan, "\n"))
	}
}

func readsIndex(plan []string, table, index string) bool {
	for _, step := range plan {
		if strings.HasPrefix(step, "SEARCH "+table+" USING ") && strings.Contains(step, " INDEX "+index+" ") {
			return true
		}
	}
	return false
}
